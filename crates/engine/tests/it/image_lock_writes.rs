//! A position lock is changed only by IMAGEPOSITIONLOCK. A raw xdata write cannot add or remove
//! it, and a locked picture's placement is written exactly: a requested value that differs at all
//! is refused, never accepted because it is small.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Common, Entity, EntityKind, Handle, Image, Insert, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use serde_json::{Value, json};

const APP: &str = "CADCRAFT_IMAGE_LOCK";

fn hooks() {
    cadcraft_engine::cmd::file::set_entity_codec(cadcraft_engine::cmd::file::EntityCodec {
        groups: cadcraft_io::entity_groups,
        entity: cadcraft_io::entity_from_groups,
    });
}

/// An IMAGE at `at`, `size` wide, locked or not.
fn add_image(s: &mut Session, at: Vec3, size: Vec2, locked: bool) -> Handle {
    let mut common = Common::default();
    common.set_image_position_locked(locked);
    let kind = EntityKind::Image(Image { insert: at, u: Vec3::new(1.0, 0.0, 0.0), v: Vec3::new(0.0, 1.0, 0.0), size, ..Image::default() });
    s.doc_mut().expect("a drawing").add(&Space::Model, common, kind).expect("an image")
}

fn image_of(s: &Session, h: Handle) -> Image {
    match &s.doc().expect("a drawing").entity(h).expect("the image").kind {
        EntityKind::Image(i) => i.clone(),
        other => panic!("not an image: {other:?}"),
    }
}

fn locked(s: &Session, h: Handle) -> bool {
    s.doc().expect("a drawing").entity(h).expect("the image").common.image_position_locked()
}

fn placements_equal(a: &Image, b: &Image) -> bool {
    a.insert == b.insert && a.u == b.u && a.v == b.v && a.size == b.size
}

/// An IMAGE list for `h` that keeps the type and gives the placement and any extra groups.
fn image_list(h: Handle, at: Vec3, size: Vec2, extra: &str) -> String {
    format!(
        "(if (entmod (list (cons -1 (handent \"{}\")) '(0 . \"IMAGE\") '(10 {} {} {}) '(11 1 0 0) '(12 0 1 0) '(13 {} {} 0) {})) 1 0)",
        h.hex(),
        at.x,
        at.y,
        at.z,
        size.x,
        size.y,
        extra
    )
}

fn lisp(s: &mut Session, code: &str) -> Value {
    s.execute("lisp", &json!({ "code": code })).expect("the expression runs")
}

/// Run `cmd` expecting a refusal that changes nothing: the drawing is the same object and both
/// history stacks are where they were.
fn refused(s: &mut Session, cmd: &str, params: Value) -> String {
    let before = s.state().expect("a state").doc.clone();
    let (undo, redo) = {
        let st = s.state().expect("a state");
        (st.undo.len(), st.redo.len())
    };
    let e = s.execute(cmd, &params).expect_err(cmd).to_string();
    let st = s.state().expect("a state");
    assert!(Arc::ptr_eq(&before, &st.doc), "{cmd} changed the drawing");
    assert_eq!((st.undo.len(), st.redo.len()), (undo, redo), "{cmd} changed history");
    e
}

#[test]
fn entmod_refuses_any_placement_difference_on_a_locked_picture() {
    hooks();
    let mut s = Session::new();
    // A picture one billion units wide: half a unit is far below its size, and still a move.
    let wide = add_image(&mut s, Vec3::ZERO, Vec2::new(1e9, 4.0), true);
    let before = image_of(&s, wide);
    let r = lisp(&mut s, &image_list(wide, Vec3::new(0.5, 0.0, 0.0), Vec2::new(1e9, 4.0), ""));
    assert_eq!(r["value"], json!("0"), "entmod returns nil");
    assert!(placements_equal(&image_of(&s, wide), &before), "the placement is unchanged");
    assert!(locked(&s, wide), "the lock stays");

    // A small picture accepts a far smaller deliberate change just as little.
    let small = add_image(&mut s, Vec3::new(20.0, 0.0, 0.0), Vec2::new(10_000.0, 4.0), true);
    let before = image_of(&s, small);
    let r = lisp(&mut s, &image_list(small, Vec3::new(20.00001, 0.0, 0.0), Vec2::new(10_000.0, 4.0), ""));
    assert_eq!(r["value"], json!("0"), "a tiny deliberate move is refused too");
    assert!(placements_equal(&image_of(&s, small), &before), "the placement is unchanged");
    assert!(locked(&s, small));
}

#[test]
fn repeated_tiny_entmod_moves_never_add_up() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, Vec3::ZERO, Vec2::new(1e9, 4.0), true);
    let before = image_of(&s, h);
    for i in 1..=100 {
        let x = f64::from(i) * 1e-13;
        let r = lisp(&mut s, &image_list(h, Vec3::new(x, 0.0, 0.0), Vec2::new(1e9, 4.0), ""));
        assert_eq!(r["value"], json!("0"), "step {i}: each tiny move is refused");
    }
    assert!(placements_equal(&image_of(&s, h), &before), "the insertion point has not moved at all");
    assert!(locked(&s, h));
}

#[test]
fn entmod_keeps_an_exact_placement_edit_with_other_values() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, Vec3::ZERO, Vec2::new(8.0, 4.0), true);
    // Colour 1 with the same placement: an ordinary value edit, accepted, and the lock stays.
    let r = lisp(&mut s, &image_list(h, Vec3::ZERO, Vec2::new(8.0, 4.0), "'(62 . 1)"));
    assert_ne!(r["value"], json!("0"), "the exact placement keeps the edit allowed");
    let e = s.doc().expect("a drawing").entity(h).expect("the image");
    assert_eq!(e.common.color, cadcraft_engine::doc::color::Color::Index(1), "the colour is written");
    assert!(locked(&s, h), "the lock stays");
    assert!(placements_equal(
        &image_of(&s, h),
        &Image { insert: Vec3::ZERO, u: Vec3::new(1.0, 0.0, 0.0), v: Vec3::new(0.0, 1.0, 0.0), size: Vec2::new(8.0, 4.0), ..Image::default() }
    ));
}

#[test]
fn refedit_save_keeps_the_original_placement_of_a_locked_picture() {
    hooks();
    let mut s = Session::new();
    let leaf = Handle(0x700);
    let mut common = Common::default();
    common.set_image_position_locked(true);
    let placed = Image {
        insert: Vec3::new(1e9, 1e9, 0.0),
        u: Vec3::new(2.0, 0.0, 0.0),
        v: Vec3::new(0.0, 2.0, 0.0),
        size: Vec2::new(4.0, 2.0),
        ..Image::default()
    };
    let mut block = Block::new("TITLE");
    block.entities.push(Entity { handle: leaf, common, kind: EntityKind::Image(placed.clone()) });
    let d = s.doc_mut().expect("a drawing");
    d.blocks.insert("TITLE".into(), Arc::new(block));
    let ins = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert { block: "TITLE".into(), insert: Vec3::new(1e9, 1e9, 0.0), ..Insert::default() }),
        )
        .expect("the reference");
    s.execute("refedit", &json!({ "handle": ins.hex() })).expect("the edit opens");
    // A writer moves the working copy by an amount below the roundoff tolerance of the editor at
    // this coordinate; the saved block must keep the picture's own values.
    let copy = s.doc().expect("a drawing").model.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).map(|e| e.handle).expect("the working copy");
    s.doc_mut()
        .expect("a drawing")
        .modify_entity(copy, |e| {
            if let EntityKind::Image(i) = &mut e.kind {
                i.insert.x += 1e-6;
            }
        })
        .expect("the working copy updates");
    s.execute("refclose", &json!({ "option": "save" })).expect("the edit saves");
    let EntityKind::Image(saved) = &s.doc().expect("a drawing").block("TITLE").expect("the block").entities.get(leaf).expect("the picture").kind
    else {
        panic!("the block keeps the picture");
    };
    assert!(saved.insert == placed.insert, "the saved placement is the block's own, not the editor's roundoff: {:?}", saved.insert);
    assert!(s.doc().expect("a drawing").block("TITLE").expect("the block").entities.get(leaf).expect("the picture").common.image_position_locked());
}

#[test]
fn xdata_cannot_add_or_remove_a_position_lock() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, Vec3::ZERO, Vec2::new(8.0, 4.0), true);
    // Remove: refused, and nothing changes.
    let e = refused(&mut s, "properties.set", json!({ "handles": [h.hex()], "xdata": { APP: null } }));
    assert!(e.to_ascii_uppercase().contains("IMAGEPOSITIONLOCK"), "the refusal names the lock command: {e}");
    assert!(locked(&s, h), "the lock stays");
    // A duplicate or another payload would turn the strict lock off: also refused.
    for groups in [json!([[1000, "v1:locked"], [1000, "v1:locked"]]), json!([[1000, "v1:other"]]), json!([])] {
        let e = refused(&mut s, "properties.set", json!({ "handles": [h.hex()], "xdata": { APP: groups } }));
        assert!(e.to_ascii_uppercase().contains("IMAGEPOSITIONLOCK"), "the refusal names the lock command: {e}");
        assert!(locked(&s, h), "the lock stays");
    }
    // Add to an unlocked picture: refused.
    let u = add_image(&mut s, Vec3::new(20.0, 0.0, 0.0), Vec2::new(8.0, 4.0), false);
    let e = refused(&mut s, "properties.set", json!({ "handles": [u.hex()], "xdata": { APP: [[1000, "v1:locked"]] } }));
    assert!(e.to_ascii_uppercase().contains("IMAGEPOSITIONLOCK"), "{e}");
    assert!(!locked(&s, u), "the unlocked picture stays unlocked");

    // The same through LISP: an empty -3 group removes, a filled one adds. Both return nil.
    let r = lisp(&mut s, &image_list(h, Vec3::ZERO, Vec2::new(8.0, 4.0), &format!("'(-3 (\"{APP}\"))")));
    assert_eq!(r["value"], json!("0"), "entmod of the lock group returns nil");
    assert!(locked(&s, h), "the lock stays");
    let r = lisp(&mut s, &image_list(u, Vec3::new(20.0, 0.0, 0.0), Vec2::new(8.0, 4.0), &format!("'(-3 (\"{APP}\" (1000 . \"v1:locked\")))")));
    assert_eq!(r["value"], json!("0"), "entmod cannot add the lock either");
    assert!(!locked(&s, u), "the unlocked picture stays unlocked");

    // Nothing was unlocked on the way, so the placement is still protected.
    let before = image_of(&s, h);
    assert!(s.execute("move", &json!({ "handles": [h.hex()], "delta": [5, 0] })).is_err(), "the picture still refuses a move");
    assert!(placements_equal(&image_of(&s, h), &before), "the refused move changed nothing");

    // A name in another case or with spaces around it is the same application.
    for app in ["cadcraft_image_lock", "  CADCraft_Image_Lock  "] {
        let e = refused(&mut s, "properties.set", json!({ "handles": [h.hex()], "xdata": { app: null } }));
        assert!(e.to_ascii_uppercase().contains("IMAGEPOSITIONLOCK"), "{app}: {e}");
        assert!(locked(&s, h));
    }
}

#[test]
fn xdata_read_and_write_back_keeps_the_position_lock() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, Vec3::ZERO, Vec2::new(8.0, 4.0), true);
    // The same lock data through entmod, with the same placement: the list is taken as given.
    let same = format!("'(-3 (\"{APP}\" (1000 . \"v1:locked\")))");
    let r = lisp(&mut s, &image_list(h, Vec3::ZERO, Vec2::new(8.0, 4.0), &same));
    assert_ne!(r["value"], json!("0"), "the unchanged lock data is written back, not refused");
    assert!(locked(&s, h), "the lock stays");
    // properties then properties.set: the same data back is accepted.
    let props = s.execute("properties", &json!({ "handles": [h.hex()] })).expect("properties reads");
    let xdata = props["objects"][0]["xdata"].clone();
    assert_eq!(xdata[APP], json!([[1000, "v1:locked"]]), "the lock is listed as xdata: {props}");
    let r = s.execute("properties.set", &json!({ "handles": [h.hex()], "xdata": xdata })).expect("writing the same data back is allowed");
    assert_eq!(r["changed"], json!(1));
    assert!(locked(&s, h), "the lock stays");
    assert!(placements_equal(
        &image_of(&s, h),
        &Image { insert: Vec3::ZERO, u: Vec3::new(1.0, 0.0, 0.0), v: Vec3::new(0.0, 1.0, 0.0), size: Vec2::new(8.0, 4.0), ..Image::default() }
    ));
}

#[test]
fn properties_set_with_another_application_leaves_the_lock() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, Vec3::ZERO, Vec2::new(8.0, 4.0), true);
    let r = s
        .execute("properties.set", &json!({ "handles": [h.hex()], "xdata": { "ACME_TAGS": [[1000, "D-07"]], "PE_URL": null } }))
        .expect("another application's data is not the lock");
    assert_eq!(r["changed"], json!(1), "the call applies its own application");
    assert!(locked(&s, h), "the lock stays");
    let props = s.execute("properties", &json!({ "handles": [h.hex()] })).expect("properties reads");
    assert_eq!(props["objects"][0]["xdata"]["ACME_TAGS"], json!([[1000, "D-07"]]), "the other data is written");
    // A refused lock change with other edits in the same call changes none of them.
    let before = s.doc().expect("a drawing").entity(h).expect("the image").common.clone();
    let e = refused(
        &mut s,
        "properties.set",
        json!({ "handles": [h.hex()], "color": 3, "layer": "NEW_LAYER", "xdata": { APP: null, "ACME_TAGS": [[1000, "D-08"]] } }),
    );
    assert!(e.to_ascii_uppercase().contains("IMAGEPOSITIONLOCK"), "{e}");
    let after = s.doc().expect("a drawing").entity(h).expect("the image").common.clone();
    assert_eq!(after.color, before.color, "the colour is unchanged");
    assert_eq!(after.layer, before.layer, "the layer is unchanged");
    assert_eq!(after.xdata, before.xdata, "the other application's data is unchanged");
    assert!(s.doc().expect("a drawing").layer("NEW_LAYER").is_none(), "the refused call added no layer");
}
