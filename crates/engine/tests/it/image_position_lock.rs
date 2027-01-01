//! Raster image position locking: the IMLOCK command, xdata persistence through save/reopen, and
//! refusal of every direct placement edit, while copies and parent moves stay allowed. The lock
//! does not change selection: a locked picture is selected exactly as main selects it.

use std::sync::Arc;

use crate::temp_dir::TempDir;
use cadcraft_engine::Input;
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, IoHooks, set_entity_codec, set_image_decoder, set_io, set_write_as};
use cadcraft_engine::doc::{Block, Common, Entity, EntityKind, Handle, Image, Insert, Line, RawTag, Space, Viewport};
use cadcraft_engine::select;
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

fn hooks() {
    cadcraft_io::dwg_worker::allow_in_process();
    crate::refedit_xref::hooks();
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    set_write_as(|d, name, o| {
        cadcraft_io::write_with(d, name, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
    });
}

/// An 8 x 4 image at `at`, locked or not, with another application's xdata kept beside the lock.
fn image(at: (f64, f64), locked: bool) -> (Common, EntityKind) {
    let mut common = Common::default();
    common.set_image_position_locked(locked);
    common.xdata.extend([RawTag { code: 1001, value: "PUT_ACME".into() }, RawTag { code: 1000, value: "keep".into() }]);
    let kind = EntityKind::Image(Image {
        insert: Vec3::new(at.0, at.1, 0.0),
        u: Vec3::new(2.0, 0.0, 0.0),
        v: Vec3::new(0.0, 2.0, 0.0),
        size: Vec2::new(4.0, 2.0),
        path: "gen/locked.png".into(),
        name: "gen".into(),
        ..Image::default()
    });
    (common, kind)
}

fn add_image(s: &mut Session, at: (f64, f64), locked: bool) -> Handle {
    let (common, kind) = image(at, locked);
    s.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap()
}

fn image_of(s: &Session, h: Handle) -> Image {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Image(i) => i.clone(),
        other => panic!("not an image: {other:?}"),
    }
}

fn locked(s: &Session, h: Handle) -> bool {
    let d = s.doc().unwrap();
    if let Some(e) = d.entity(h) {
        return e.common.image_position_locked();
    }
    d.blocks.values().find_map(|b| b.entities.get(h)).is_some_and(|e| e.common.image_position_locked())
}

fn query(s: &mut Session, h: Handle) -> Value {
    s.execute("imagepositionlock", &json!({ "handle": h.hex() })).unwrap()
}

fn set_lock(s: &mut Session, h: Handle, want: bool) -> Value {
    s.execute("imagepositionlock", &json!({ "handle": h.hex(), "locked": want })).unwrap()
}

fn stacks(s: &Session) -> (usize, usize) {
    let st = s.state().unwrap();
    (st.undo.len(), st.redo.len())
}

/// Run `cmd` expecting a locked-image refusal that changes nothing at all.
fn refused(s: &mut Session, cmd: &str, params: Value) -> String {
    let before = s.state().unwrap().doc.clone();
    let dirty = s.state().unwrap().is_dirty();
    let (undo, redo) = stacks(s);
    let e = s.execute(cmd, &params).expect_err(cmd).to_string();
    assert!(e.to_lowercase().contains("locked"), "{cmd}: {e}");
    let st = s.state().unwrap();
    assert!(Arc::ptr_eq(&before, &st.doc), "{cmd} changed the drawing");
    assert_eq!((st.undo.len(), st.redo.len()), (undo, redo), "{cmd} changed history");
    assert_eq!(st.is_dirty(), dirty, "{cmd} changed the dirty state");
    e
}

fn block_with_image(s: &mut Session, locked: bool) -> (Handle, Handle) {
    let (common, kind) = image((0.0, 0.0), locked);
    let leaf = Handle(0x700);
    let mut block = Block::new("TITLE");
    block.entities.push(Entity { handle: leaf, common, kind });
    let d = s.doc_mut().unwrap();
    d.blocks.insert("TITLE".into(), Arc::new(block));
    let ins = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "TITLE".into(), ..Insert::default() })).unwrap();
    (leaf, ins)
}

fn block_image(s: &Session, leaf: Handle) -> Image {
    match &s.doc().unwrap().block("TITLE").unwrap().entities.get(leaf).unwrap().kind {
        EntityKind::Image(i) => i.clone(),
        _ => panic!("not an image"),
    }
}

#[test]
fn lock_command_locks_unlocks_reports_and_is_undoable() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, (0.0, 0.0), false);
    assert_eq!(stacks(&s), (0, 0));
    assert_eq!(query(&mut s, h)["locked"], false);
    assert_eq!(stacks(&s), (0, 0), "a query records no step");
    let r = set_lock(&mut s, h, false);
    assert_eq!((r["locked"].clone(), r["changed"].clone()), (json!(false), json!(false)));
    assert_eq!(stacks(&s), (0, 0), "an unchanged request records no step");
    let r = s.execute("imagepositionlock", &json!({ "handle": h.hex(), "locked": true })).unwrap();
    assert_eq!((r["locked"].clone(), r["changed"].clone()), (json!(true), json!(true)));
    assert!(r["message"].as_str().unwrap().contains("locked"), "{r}");
    assert!(locked(&s, h));
    assert_eq!(stacks(&s), (1, 0));
    let placed = image_of(&s, h);
    s.execute("undo", &json!({})).unwrap();
    assert!(!locked(&s, h));
    assert_eq!(image_of(&s, h), placed, "undo does not move the picture");
    s.execute("redo", &json!({})).unwrap();
    assert!(locked(&s, h));
    assert_eq!(image_of(&s, h), placed, "redo does not move the picture");
    // A cancelled command and invalid/ambiguous input record nothing and change nothing.
    let before = s.state().unwrap().doc.clone();
    for params in [json!({ "handle": h.hex(), "locked": "true" }), json!({ "handle": "ZZZZ", "locked": true }), json!({ "locked": true })] {
        assert!(s.execute("imagepositionlock", &params).is_err());
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        assert_eq!(stacks(&s), (1, 0));
    }
    let a = add_image(&mut s, (100.0, 0.0), false);
    let b = add_image(&mut s, (200.0, 0.0), false);
    s.set_selection(vec![a, b]);
    let r = s.execute("imagepositionlock", &json!({ "locked": true })).unwrap();
    assert_eq!(r["count"], json!(2));
    assert_eq!(r["handles"].as_array().unwrap().len(), 2);
    assert!(locked(&s, a) && locked(&s, b), "every directly selected image is acted on");
    assert!(r["message"].as_str().unwrap().contains("Locked 2 images"), "{r}");
    s.cancel();
}

#[test]
fn interactive_lock_command_changes_one_step_and_uses_imlock_alias() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, (0.0, 0.0), false);
    s.set_selection(vec![h]);
    s.start("imagepositionlock").unwrap();
    s.input(Input::Text("lock".into())).unwrap();
    assert!(locked(&s, h));
    assert_eq!(stacks(&s), (1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert!(!locked(&s, h));
    s.set_selection(vec![h]);
    s.cmdline("imlock").unwrap();
    s.input(Input::Text("lock".into())).unwrap();
    assert!(locked(&s, h), "IMLOCK alias locks the selected image");
    // Enter takes the displayed default in both states for a directly selected image.
    s.start("imagepositionlock").unwrap();
    s.input(Input::Enter).unwrap();
    assert!(!locked(&s, h), "Enter takes the displayed Unlock default");
    s.start("imagepositionlock").unwrap();
    s.input(Input::Enter).unwrap();
    assert!(locked(&s, h), "Enter takes the displayed Lock default");
}

#[test]
fn only_the_one_canonical_payload_locks_and_unlock_keeps_other_data() {
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let canonical = Common { xdata: vec![tag(1001, "CADCRAFT_IMAGE_LOCK"), tag(1000, "v1:locked")], ..Common::default() };
    assert!(canonical.image_position_locked());
    for xdata in [
        vec![tag(1001, "CADCRAFT_IMAGE_LOCK")],
        vec![tag(1001, "CADCRAFT_IMAGE_LOCK"), tag(1000, "v1:unlocked")],
        vec![tag(1001, "CADCRAFT_IMAGE_LOCK"), tag(1000, "v1:locked"), tag(1070, "1")],
        vec![tag(1001, "CADCRAFT_IMAGE_LOCK"), tag(1000, "v1:locked"), tag(1001, "CADCRAFT_IMAGE_LOCK"), tag(1000, "v1:locked")],
        vec![tag(1001, "CADCRAFT_IMAGE_LOCK"), tag(1000, "V1:LOCKED")],
    ] {
        assert!(!Common { xdata, ..Common::default() }.image_position_locked(), "a malformed payload never locks");
    }
    let mut common = Common { xdata: vec![tag(1001, "PUT_ACME"), tag(1000, "keep")], ..Common::default() };
    common.set_image_position_locked(true);
    common.set_image_position_locked(true);
    assert_eq!(common.xdata.iter().filter(|t| t.code == 1001 && t.value == "CADCRAFT_IMAGE_LOCK").count(), 1);
    common.set_image_position_locked(false);
    assert!(!common.image_position_locked());
    assert_eq!(common.xdata, vec![tag(1001, "PUT_ACME"), tag(1000, "keep")], "unlocking removes only the lock group");
}

#[test]
fn save_reopen_and_new_from_template_keep_the_lock_xdata() {
    hooks();
    let mut s = Session::new();
    let a = add_image(&mut s, (0.0, 0.0), true);
    let b = add_image(&mut s, (100.0, 0.0), false);
    let dir = TempDir::new("image-lock");
    for name in ["lock.dxf", "lock.dwg", "lock.dwt"] {
        let path = dir.path_str(name);
        s.execute("saveas", &json!({ "path": path })).unwrap();
        s.execute("open", &json!({ "path": path })).unwrap();
        assert!(locked(&s, a), "{name}: the locked image keeps its state");
        assert!(!locked(&s, b), "{name}: the unlocked image keeps its state");
        assert_eq!(image_of(&s, a).insert, Vec3::ZERO, "{name}: placement");
        assert_eq!(image_of(&s, b).insert, Vec3::new(100.0, 0.0, 0.0), "{name}: placement");
        assert!(
            s.doc().unwrap().entity(a).unwrap().common.xdata.iter().any(|t| t.code == 1001 && t.value == "CADCRAFT_IMAGE_LOCK"),
            "{name}: lock xdata is saved"
        );
    }
    let dwt = dir.path_str("title.dwt");
    s.execute("saveas", &json!({ "path": dwt })).unwrap();
    s.execute("new", &json!({ "template": dwt })).unwrap();
    assert!(locked(&s, a), "a new drawing from the template keeps the locked image");
    assert!(!locked(&s, b), "and the unlocked one");
}

#[test]
fn direct_placement_edits_refuse_atomically_and_unlock_allows_them() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, (0.0, 0.0), true);
    let hx = h.hex();
    refused(&mut s, "move", json!({ "handles": [hx], "delta": [5, 5] }));
    refused(&mut s, "rotate", json!({ "handles": [hx], "base": [0, 0], "angle": 45 }));
    refused(&mut s, "scale", json!({ "handles": [hx], "base": [0, 0], "factor": 2 }));
    refused(&mut s, "scale", json!({ "handles": [hx], "base": [0, 0], "x": 2, "y": 3 }));
    refused(&mut s, "mirror", json!({ "handles": [hx], "p1": [0, 0], "p2": [0, 10], "erase": true }));
    refused(&mut s, "align", json!({ "handles": [hx], "s1": [0, 0], "d1": [5, 5] }));
    refused(&mut s, "mocoro", json!({ "handles": [hx], "base": [0, 0], "ops": [{"move": [5, 5]}] }));
    refused(&mut s, "grip.stretch", json!({ "handle": hx, "index": 0, "to": [5, 5] }));
    refused(&mut s, "grip.move", json!({ "handles": [hx], "base": [0, 0], "to": [5, 5], "mode": "move" }));
    refused(&mut s, "grip.rotate", json!({ "handles": [hx], "base": [0, 0], "angle": 45 }));
    refused(&mut s, "stretch", json!({ "window": [[-10, -10], [20, 10]], "delta": [5, 0] }));
    refused(&mut s, "stretch", json!({ "fence": [[-1, 2], [9, 2]], "delta": [5, 0] }));
    refused(&mut s, "chspace", json!({ "handles": [hx], "to": "Layout1" }));
    let e = refused(&mut s, "move", json!({ "handles": [hx], "delta": [5, 5] }));
    assert!(e.contains(&hx) && e.to_uppercase().contains("IMAGEPOSITIONLOCK"), "the refusal tells the user how to unlock: {e}");
    // A zero displacement changes nothing and is not refused.
    s.execute("stretch", &json!({ "window": [[-10, -10], [20, 10]], "delta": [0, 0] })).unwrap();
    // Flatten is refused only when it would move the image's Z placement.
    s.execute("flatten", &json!({ "handles": [hx] })).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Image(i) = &mut e.kind {
                i.insert.z = 2.0;
            }
        })
        .unwrap();
    refused(&mut s, "flatten", json!({ "handles": [hx] }));
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Image(i) = &mut e.kind {
                i.insert.z = 0.0;
            }
        })
        .unwrap();
    // An explicit unlock permits the move; locking again protects the new place.
    set_lock(&mut s, h, false);
    s.execute("move", &json!({ "handles": [hx], "delta": [5, 5] })).unwrap();
    assert_eq!(image_of(&s, h).insert, Vec3::new(5.0, 5.0, 0.0));
    set_lock(&mut s, h, true);
    refused(&mut s, "move", json!({ "handles": [hx], "delta": [5, 5] }));
}

#[test]
fn mixed_edit_refuses_whole_selection_and_copies_and_parent_moves_are_allowed() {
    hooks();
    let mut s = Session::new();
    let img = add_image(&mut s, (0.0, 0.0), true);
    let line = s.execute("line", &json!({ "points": [[20.0, 0.0], [30.0, 0.0]] })).unwrap();
    let lh = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    let line_before = (**s.doc().unwrap().entity(lh).unwrap()).clone();
    refused(&mut s, "move", json!({ "handles": [img.hex(), lh.hex()], "delta": [5, 5] }));
    assert_eq!(**s.doc().unwrap().entity(lh).unwrap(), line_before, "the line did not move either");
    // Copies place new objects and keep the lock xdata; deletion is not a move.
    let r = s.execute("copy", &json!({ "handles": [img.hex()], "delta": [0, 20] })).unwrap();
    let copy = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    assert!(locked(&s, copy) && image_of(&s, copy).insert == Vec3::new(0.0, 20.0, 0.0));
    assert_eq!(image_of(&s, img).insert, Vec3::ZERO);
    s.execute("erase", &json!({ "handles": [copy.hex()] })).unwrap();
    // MIRROR without erase, and copy transforms, are allowed.
    s.execute("mirror", &json!({ "handles": [img.hex()], "p1": [0, 0], "p2": [0, 10] })).unwrap();
    s.execute("rotate", &json!({ "handles": [img.hex()], "base": [0, 0], "angle": 90, "copy": true })).unwrap();
    // A block reference whose definition holds a locked image is a parent and may move; the leaf's
    // local placement stays where it was.
    let mut s = Session::new();
    let (leaf, ins) = block_with_image(&mut s, true);
    let before = block_image(&s, leaf);
    s.execute("move", &json!({ "handles": [ins.hex()], "delta": [10, 10] })).unwrap();
    assert_eq!(block_image(&s, leaf), before, "the image keeps its local block placement");
    assert!(matches!(&s.doc().unwrap().entity(ins).unwrap().kind, EntityKind::Insert(i) if i.insert.x == 10.0));
}

#[test]
fn viewport_boundary_partner_cannot_move_a_locked_image() {
    hooks();
    let mut s = Session::new();
    let img = add_image(&mut s, (20.0, 0.0), true);
    let placed = image_of(&s, img);
    let vp = s
        .doc_mut()
        .unwrap()
        .add(&Space::Model, Common::default(), EntityKind::Viewport(Viewport { clip: Some(img), ..Viewport::default() }))
        .unwrap();
    let e = refused(&mut s, "move", json!({ "handles": [vp.hex()], "delta": [5, 0] }));
    assert!(e.contains(&img.hex()), "the refusal names the locked image: {e}");
    assert_eq!(image_of(&s, img), placed, "the locked image did not move with the viewport partner");
    set_lock(&mut s, img, false);
    s.execute("move", &json!({ "handles": [vp.hex()], "delta": [5, 0] })).unwrap();
    assert_eq!(image_of(&s, img).insert.x, 25.0, "the unlocked control moves both");
}

#[test]
fn mocoro_refuses_before_any_copy_for_a_locked_viewport_partner() {
    hooks();
    let mut s = Session::new();
    let img = add_image(&mut s, (20.0, 0.0), true);
    let placed = image_of(&s, img);
    let vp = s
        .doc_mut()
        .unwrap()
        .add(&Space::Model, Common::default(), EntityKind::Viewport(Viewport { clip: Some(img), ..Viewport::default() }))
        .unwrap();
    let before = s.doc().unwrap().model.len();
    let e = refused(&mut s, "mocoro", json!({ "handles": [vp.hex()], "base": [0, 0], "ops": [{"copy": [10, 10]}, {"move": [5, 0]}] }));
    assert!(e.contains(&img.hex()), "the refusal names the locked image: {e}");
    assert_eq!(image_of(&s, img), placed, "the locked image stayed in place");
    assert_eq!(s.doc().unwrap().model.len(), before, "no copy was placed before the refusal");
    // A copy-only MOCORO still works and copies the viewport with its image partner.
    let r = s.execute("mocoro", &json!({ "handles": [vp.hex()], "base": [0, 0], "ops": [{"copy": [10, 10]}] })).unwrap();
    assert!(!r["handles"].as_array().unwrap().is_empty(), "the copy returns the new handles");
    assert_eq!(image_of(&s, img), placed, "the original image did not move");
    assert!(s.doc().unwrap().model.len() > before, "the copy was placed");
}

#[test]
fn imlock_preselection_acts_on_images_and_skips_other_objects() {
    hooks();
    let mut s = Session::new();
    let img = add_image(&mut s, (0.0, 0.0), true);
    let line = s.execute("line", &json!({ "points": [[0.0, 10.0], [10.0, 10.0]] })).unwrap();
    let lh = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    let history = stacks(&s);
    s.set_selection(vec![img, lh]);
    let r = s.execute("imagepositionlock", &json!({ "locked": false })).unwrap();
    assert!(!locked(&s, img), "the selected image is unlocked despite the skipped line");
    assert_eq!(r["skipped"], json!(1));
    assert_eq!(r["count"], json!(1));
    let msg = r["message"].as_str().unwrap();
    assert!(msg.contains("unlocked") && msg.contains("1 other object") && msg.contains("skipped"), "{msg}");
    assert_eq!(stacks(&s), (history.0 + 1, history.1), "the mixed selection is one undoable action");
    let r = s.execute("imagepositionlock", &json!({})).unwrap();
    assert_eq!(r["locked"], json!(false));
    assert!(r["message"].as_str().unwrap().contains("1 other object") && r["message"].as_str().unwrap().contains("skipped"));
    // Two images plus a line: both images are acted on and the message states the counts.
    let a = add_image(&mut s, (100.0, 0.0), true);
    let b = add_image(&mut s, (200.0, 0.0), false);
    s.set_selection(vec![a, b, lh]);
    let r = s.execute("imagepositionlock", &json!({ "locked": true })).unwrap();
    assert_eq!(r["count"], json!(2));
    assert_eq!(r["skipped"], json!(1));
    assert_eq!(r["changedCount"], json!(1));
    let msg = r["message"].as_str().unwrap();
    assert!(msg.contains("Locked 1 of 2 images") && msg.contains("1 already locked") && msg.contains("1 other object"), "{msg}");
    assert!(locked(&s, a) && locked(&s, b));
    let r = s.execute("imagepositionlock", &json!({ "locked": false })).unwrap();
    assert_eq!(r["changedCount"], json!(2));
    let msg = r["message"].as_str().unwrap();
    assert!(msg.contains("Unlocked 2 images") && msg.contains("1 other object"), "{msg}");
    assert!(!locked(&s, a) && !locked(&s, b));
}

#[test]
fn imlock_all_pick_acts_on_images_with_safe_default_and_skipped_count() {
    hooks();
    let mut s = Session::new();
    let img = add_image(&mut s, (0.0, 0.0), true);
    let line = s.execute("line", &json!({ "points": [[0.0, 10.0], [10.0, 10.0]] })).unwrap();
    let lh = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    let before = s.state().unwrap().doc.clone();
    let dirty = s.state().unwrap().is_dirty();
    let history = stacks(&s);
    s.start("imagepositionlock").unwrap();
    // The pick route receives every object ALL selects; the line is skipped and counted.
    s.input(Input::Pick(vec![img, lh])).unwrap();
    assert!(s.log.iter().any(|l| l.contains("1 image selected") && l.contains("1 other object") && l.contains("skipped")), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.contains("defaults to Lock")), "a mixed pick defaults to Lock: {:?}", s.log);
    assert!(s.state().unwrap().doc.entity(img).is_some(), "the image remains selected");
    s.input(Input::Enter).unwrap();
    assert!(locked(&s, img), "Enter with a skipped object does not silently unlock the image");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "the no-op Lock leaves the drawing unchanged");
    assert_eq!(stacks(&s), history, "Enter leaves history unchanged");
    assert_eq!(s.state().unwrap().is_dirty(), dirty);
    assert!(s.log.iter().rev().any(|l| l.contains("already locked") && l.contains("1 other object")), "{:?}", s.log);
    // Explicit Unlock acts on the selected image, skips the line and says so.
    s.set_selection(vec![img, lh]);
    s.start("imagepositionlock").unwrap();
    s.input(Input::Text("unlock".into())).unwrap();
    assert!(!locked(&s, img));
    assert_eq!(stacks(&s).0, history.0 + 1);
    assert!(s.log.iter().rev().any(|l| l.contains("unlocked") && l.contains("1 other object")), "{:?}", s.log);
    // Two images, one locked and one unlocked, plus a line: ALL + Enter defaults to Lock and never
    // silently unlocks the locked one; explicit Unlock unlocks both and reports the counts.
    let mut s = Session::new();
    let a = add_image(&mut s, (0.0, 0.0), true);
    let b = add_image(&mut s, (100.0, 0.0), false);
    let l2 = s.execute("line", &json!({ "points": [[0.0, 10.0], [10.0, 10.0]] })).unwrap();
    let l2 = Handle::parse_hex(l2["handles"][0].as_str().unwrap()).unwrap();
    s.start("imagepositionlock").unwrap();
    s.input(Input::Pick(vec![a, b, l2])).unwrap();
    assert!(locked(&s, a) && !locked(&s, b), "picking only selects the targets and reports them");
    assert!(
        s.log.iter().any(|l| l.contains("2 images selected") && l.contains("1 locked, 1 unlocked") && l.contains("1 other object")),
        "{:?}",
        s.log
    );
    s.input(Input::Enter).unwrap();
    assert!(locked(&s, a), "Enter with several images never unlocks the locked image");
    assert!(locked(&s, b), "Enter with several images locks the unlocked image");
    assert!(
        s.log.iter().rev().any(|l| l.contains("Locked 1 of 2 images") && l.contains("1 already locked") && l.contains("1 other object")),
        "{:?}",
        s.log
    );
    s.set_selection(vec![a, b, l2]);
    s.start("imagepositionlock").unwrap();
    s.input(Input::Text("unlock".into())).unwrap();
    assert!(!locked(&s, a) && !locked(&s, b), "explicit Unlock unlocks every selected image");
    assert!(s.log.iter().rev().any(|l| l.contains("Unlocked 2 images") && l.contains("1 other object")), "{:?}", s.log);
}

/// An image on `LOCKED`, a locked layer, locked or not.
fn add_image_on_locked_layer(s: &mut Session, at: (f64, f64), lock: bool) -> Handle {
    let (mut common, kind) = image(at, lock);
    common.layer = "LOCKED".into();
    s.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap()
}

/// A drawing with a locked layer holding an unlocked and a locked image, and a free image on layer 0.
/// `properties.set` leaves the objects on the locked layer alone, which IMLOCK is to match.
fn locked_layer_drawing() -> (Session, Handle, Handle, Handle) {
    hooks();
    let mut s = Session::new();
    s.doc_mut().unwrap().ensure_layer("LOCKED");
    s.doc_mut().unwrap().layer_mut("LOCKED").unwrap().locked = true;
    let held_unlocked = add_image_on_locked_layer(&mut s, (0.0, 0.0), false);
    let held_locked = add_image_on_locked_layer(&mut s, (50.0, 0.0), true);
    let free = add_image(&mut s, (100.0, 0.0), false);
    let r = s.execute("properties.set", &json!({ "handles": [held_unlocked.hex()], "color": 1 })).unwrap();
    assert_eq!(r["changed"], json!(0), "properties.set leaves the object on a locked layer alone");
    (s, held_unlocked, held_locked, free)
}

#[test]
fn imlock_by_handle_leaves_an_image_on_a_locked_layer_unchanged() {
    let (mut s, held_unlocked, held_locked, _) = locked_layer_drawing();
    let before = s.state().unwrap().doc.clone();
    let dirty = s.state().unwrap().is_dirty();
    let history = stacks(&s);
    for (h, want) in [(held_unlocked, true), (held_locked, false)] {
        let r = set_lock(&mut s, h, want);
        assert_eq!(r["changed"], json!(false));
        assert_eq!(r["changedCount"], json!(0));
        assert_eq!(r["lockedLayer"], json!(1));
        assert_eq!(r["locked"], json!(!want), "the result gives the state the image is still in: {r}");
        let msg = r["message"].as_str().unwrap();
        assert!(msg.contains("1 image was on a locked layer") && msg.contains("Nothing was changed"), "{msg}");
        assert!(!msg.contains("Image position locked") && !msg.contains("Image position unlocked"), "{msg}");
    }
    assert!(!locked(&s, held_unlocked) && locked(&s, held_locked));
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "a refused request leaves the drawing alone");
    assert_eq!(stacks(&s), history);
    assert_eq!(s.state().unwrap().is_dirty(), dirty);
    // Unlocking the layer makes the image editable again.
    s.doc_mut().unwrap().layer_mut("LOCKED").unwrap().locked = false;
    let r = set_lock(&mut s, held_locked, false);
    assert_eq!((r["changed"].clone(), r["lockedLayer"].clone()), (json!(true), json!(0)));
    assert!(!locked(&s, held_locked));
}

#[test]
fn imlock_by_handle_and_block_leaves_a_nested_image_on_a_locked_layer_unchanged() {
    let (mut s, ..) = locked_layer_drawing();
    let (mut common, kind) = image((0.0, 0.0), false);
    common.layer = "LOCKED".into();
    let leaf = Handle(0x700);
    let mut block = Block::new("TITLE");
    block.entities.push(Entity { handle: leaf, common, kind });
    s.doc_mut().unwrap().blocks.insert("TITLE".into(), Arc::new(block));
    let history = stacks(&s);
    let r = s.execute("imagepositionlock", &json!({ "handle": leaf.hex(), "block": "TITLE", "locked": true })).unwrap();
    assert_eq!((r["changed"].clone(), r["lockedLayer"].clone()), (json!(false), json!(1)), "{r}");
    assert!(!locked(&s, leaf));
    assert_eq!(stacks(&s), history);
}

#[test]
fn imlock_preselection_changes_only_images_off_locked_layers_and_counts_the_rest() {
    let (mut s, held_unlocked, held_locked, free) = locked_layer_drawing();
    let history = stacks(&s);
    s.set_selection(vec![held_unlocked, held_locked, free]);
    let r = s.execute("imagepositionlock", &json!({ "locked": true })).unwrap();
    assert!(locked(&s, free) && !locked(&s, held_unlocked) && locked(&s, held_locked));
    assert_eq!((r["count"].clone(), r["changedCount"].clone(), r["lockedLayer"].clone()), (json!(3), json!(1), json!(2)), "{r}");
    assert_eq!(r["changed"], json!(true));
    assert_eq!(r["locked"], Value::Null, "the images are not all locked: {r}");
    let msg = r["message"].as_str().unwrap();
    assert!(msg.contains("Image position locked.") && msg.contains("2 images were on a locked layer"), "{msg}");
    assert_eq!(stacks(&s).0, history.0 + 1, "the one image that changed is one undoable step");
    // Only images on the locked layer selected: nothing changes and nothing is recorded.
    let history = stacks(&s);
    let before = s.state().unwrap().doc.clone();
    s.set_selection(vec![held_unlocked, held_locked]);
    let r = s.execute("imagepositionlock", &json!({ "locked": false })).unwrap();
    assert_eq!((r["changed"].clone(), r["lockedLayer"].clone()), (json!(false), json!(2)));
    assert!(r["message"].as_str().unwrap().contains("Nothing was changed"), "{r}");
    assert!(!locked(&s, held_unlocked) && locked(&s, held_locked));
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(stacks(&s), history);
}

#[test]
fn imlock_interactive_pick_leaves_images_on_locked_layers_unchanged_and_counts_them() {
    let (mut s, held_unlocked, held_locked, free) = locked_layer_drawing();
    let before = s.state().unwrap().doc.clone();
    let history = stacks(&s);
    s.start("imagepositionlock").unwrap();
    s.input(Input::Pick(vec![held_unlocked, held_locked])).unwrap();
    s.input(Input::Text("unlock".into())).unwrap();
    assert!(!locked(&s, held_unlocked) && locked(&s, held_locked), "the pick route leaves both images as they were");
    assert!(s.log.iter().rev().any(|l| l.contains("Nothing was changed") && l.contains("2 images were on a locked layer")), "{:?}", s.log);
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(stacks(&s), history);
    // The same pick with a free image beside them changes only the free one.
    let free_locked = add_image(&mut s, (150.0, 0.0), true);
    s.start("imagepositionlock").unwrap();
    s.input(Input::Pick(vec![held_locked, free_locked])).unwrap();
    s.input(Input::Text("unlock".into())).unwrap();
    assert!(!locked(&s, free_locked) && locked(&s, held_locked));
    assert!(!locked(&s, free));
    assert!(s.log.iter().rev().any(|l| l.contains("Image position unlocked") && l.contains("1 image was on a locked layer")), "{:?}", s.log);
}

#[test]
fn imlock_acts_only_on_directly_selected_images_and_refuses_block_references() {
    hooks();
    let mut s = Session::new();
    let (leaf, ins) = block_with_image(&mut s, false);
    s.set_selection(vec![ins]);
    let e = s.execute("imagepositionlock", &json!({ "locked": true })).expect_err("a block reference is not a direct image selection").to_string();
    assert!(e.to_lowercase().contains("directly"), "the refusal states the direct-image rule: {e}");
    assert!(!locked(&s, leaf), "no block search locked the nested image");
    // The interactive prompt applies the same direct-image rule when a block reference is picked.
    s.set_selection(Vec::new());
    s.start("imagepositionlock").unwrap();
    s.input(Input::Pick(vec![ins])).unwrap();
    assert!(!locked(&s, leaf));
    assert!(s.current_prompt().is_some(), "the prompt asks again for a direct image");
    assert!(s.log.iter().any(|l| l.contains("directly")), "the prompt tells the user the rule: {:?}", s.log);
    s.cancel();
    // An explicit handle and block still reaches a nested image.
    s.execute("imagepositionlock", &json!({ "handle": leaf.hex(), "block": "TITLE", "locked": true })).unwrap();
    assert!(locked(&s, leaf), "explicit handle and block still reaches a nested image");
}

#[test]
fn imlock_refuses_shared_block_selection_consistently() {
    hooks();
    for extra_line in [false, true] {
        let mut s = Session::new();
        let (common, kind) = image((0.0, 0.0), false);
        let leaf = Handle(0x700);
        let mut title = Block::new("TITLE");
        title.entities.push(Entity { handle: leaf, common, kind });
        let mut parent = Block::new("PARENT");
        for h in [0x701u64, 0x702] {
            parent.entities.push(Entity::new(Handle(h), EntityKind::Insert(Insert { block: "TITLE".into(), ..Insert::default() })));
        }
        if extra_line {
            parent.entities.push(Entity::new(Handle(0x703), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        }
        let d = s.doc_mut().unwrap();
        d.blocks.insert("TITLE".into(), Arc::new(title));
        d.blocks.insert("PARENT".into(), Arc::new(parent));
        let top = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "PARENT".into(), ..Insert::default() })).unwrap();
        // Selection-first and interactive-pick routes both refuse the same shared block reference.
        s.set_selection(vec![top]);
        assert!(s.execute("imagepositionlock", &json!({ "locked": true })).is_err(), "extra_line={extra_line}");
        assert!(!locked(&s, leaf), "the shared image stays unlocked");
        s.set_selection(Vec::new());
        s.start("imagepositionlock").unwrap();
        s.input(Input::Pick(vec![top])).unwrap();
        assert!(!locked(&s, leaf), "the prompt cannot lock the same shared image");
        assert!(s.current_prompt().is_some());
        s.cancel();
    }
}

#[test]
fn grip_stretch_keeps_a_coincident_locked_image_passive_unless_copying() {
    hooks();
    for mode in ["single", "multi", "copy"] {
        let mut s = Session::new();
        let image = add_image(&mut s, (0.0, 0.0), true);
        let placement = image_of(&s, image);
        let line = s
            .doc_mut()
            .unwrap()
            .add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(4.0, 0.0, 0.0) }))
            .unwrap();
        let handles = [line.hex(), image.hex()];
        // Along the picture's diagonal, where its corner can follow: a corner grip keeps the proportion.
        let [corner, _, opposite, _] = placement.corners();
        let to = corner + (corner - opposite) * 0.5;
        let params = if mode == "single" {
            json!({ "handle": line.hex(), "handles": handles, "index": 0, "to": [to.x, to.y] })
        } else {
            json!({ "grips": [[line.hex(), 0]], "handles": handles, "delta": [to.x, to.y], "copy": mode == "copy" })
        };
        let result = s.execute("grip.stretch", &params).unwrap();
        assert_eq!(image_of(&s, image), placement);
        if mode == "copy" {
            assert_eq!(result["handles"].as_array().unwrap().len(), 2, "copy includes the coincident image");
            assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::Image(i) if i.insert.xy().near(to, 1e-9))));
        } else {
            assert_eq!(result["handles"], json!([line.hex()]));
            assert!(matches!(&s.doc().unwrap().entity(line).unwrap().kind, EntityKind::Line(l) if l.a.xy().near(to, 1e-9)));
        }
    }
}

#[test]
fn arrays_and_block_conversion_do_not_move_locked_pictures() {
    hooks();
    for keep in ["convert", "delete"] {
        let mut s = Session::new();
        let leaf = add_image(&mut s, (0.0, 0.0), true);
        refused(&mut s, "block", json!({"name": "BLK", "base": [0.0, 0.0], "handles": [leaf.hex()], "keep": keep}));
        assert!(s.doc().unwrap().blocks.is_empty());
        assert!(s.doc().unwrap().entity(leaf).is_some());
    }
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), true);
    s.execute("block", &json!({"name": "BLK", "base": [0.0, 0.0], "handles": [leaf.hex()], "keep": "retain"})).unwrap();
    assert!(s.doc().unwrap().entity(leaf).is_some() && locked(&s, leaf), "retain copies and keeps the original");

    for (cmd, mut p) in
        [("arrayrect", json!({"rows": 1, "cols": 2, "colSpacing": 15.0})), ("arraypolar", json!({"center": [0.0, 0.0], "count": 3, "angle": 360.0}))]
    {
        let mut s = Session::new();
        let leaf = add_image(&mut s, (0.0, 0.0), true);
        p["handles"] = json!([leaf.hex()]);
        refused(&mut s, cmd, p);
        assert!(s.doc().unwrap().entity(leaf).is_some(), "{cmd} moved the picture");
    }
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), true);
    s.execute("arrayrect", &json!({"handles": [leaf.hex()], "rows": 1, "cols": 2, "colSpacing": 15.0, "associative": false})).unwrap();
    assert!(s.doc().unwrap().entity(leaf).is_some() && locked(&s, leaf), "a separate array only copies");
}

fn image_entmod(h: Handle, at: Vec3, color: i32) -> String {
    format!(
        "(if (entmod (list (cons -1 (handent \"{}\")) '(0 . \"IMAGE\") '(10 {} {} {}) '(11 2 0 0) '(12 0 2 0) '(13 4 2 0) '(62 . {color}))) 1 0)",
        h.hex(),
        at.x,
        at.y,
        at.z
    )
}

fn image_list(cmd: &str, h: Handle, at: Vec3, size: Vec2, extra: &str) -> String {
    format!(
        "({cmd} (list (cons -1 (handent \"{}\")) '(0 . \"IMAGE\") '(10 {} {} {}) '(11 2 0 0) '(12 0 2 0) '(13 {} {} 0) {}))",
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

#[test]
fn entmod_refuses_placement_and_lock_xdata_changes_but_allows_value_edits() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, (0.0, 0.0), true);
    let placed = image_of(&s, h);
    // A tiny placement difference is still a move; an exact placement edit keeps the lock.
    let r = s.execute("lisp", &json!({ "code": image_entmod(h, Vec3::new(0.00001, 0.0, 0.0), 1) })).unwrap();
    assert_eq!(r["value"], json!("0"), "a tiny placement write is refused");
    assert_eq!(image_of(&s, h), placed);
    assert!(locked(&s, h));
    let r = lisp(&mut s, &format!("(if {} 1 0)", image_list("entmod", h, Vec3::ZERO, Vec2::new(4.0, 2.0), "'(62 . 1)")));
    assert_eq!(r["value"], json!("1"), "the same placement with a colour edit is allowed");
    assert!(locked(&s, h));
    let now = image_of(&s, h);
    assert_eq!((now.insert, now.u, now.v, now.size), (placed.insert, placed.u, placed.v, placed.size), "the colour edit keeps the placement");
    // Lock xdata cannot be added or removed through entmod, but the same lock data may be written back.
    let r = lisp(&mut s, &format!("(if {} 1 0)", image_list("entmod", h, Vec3::ZERO, Vec2::new(4.0, 2.0), "'(-3 (\"CADCRAFT_IMAGE_LOCK\"))")));
    assert_eq!(r["value"], json!("0"), "removing the lock through entmod is refused");
    assert!(locked(&s, h));
    let same = "'(-3 (\"CADCRAFT_IMAGE_LOCK\" (1000 . \"v1:locked\")))";
    let r = lisp(&mut s, &format!("(if {} 1 0)", image_list("entmod", h, Vec3::ZERO, Vec2::new(4.0, 2.0), same)));
    assert_eq!(r["value"], json!("1"), "writing the same lock data back is allowed");
    assert!(locked(&s, h));
    let u = add_image(&mut s, (20.0, 0.0), false);
    let r = lisp(&mut s, &format!("(if {} 1 0)", image_list("entmod", u, Vec3::new(20.0, 0.0, 0.0), Vec2::new(4.0, 2.0), same)));
    assert_eq!(r["value"], json!("0"), "adding a lock through entmod is refused");
    assert!(!locked(&s, u));
    // Unprotected line xdata named the same remains allowed.
    let line = s.execute("line", &json!({ "points": [[0.0, 10.0], [1.0, 10.0]] })).unwrap();
    let lh = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    s.execute("properties.set", &json!({ "handles": [lh.hex()], "xdata": { "CADCRAFT_IMAGE_LOCK": [[1000, "v1:locked"]] } })).unwrap();
}

#[test]
fn properties_xdata_cannot_change_a_lock_and_other_edits_are_allowed() {
    hooks();
    let app = "CADCRAFT_IMAGE_LOCK";
    let mut s = Session::new();
    let h = add_image(&mut s, (0.0, 0.0), true);
    let placed = image_of(&s, h);
    for app_name in [app, "cadcraft_image_lock", "  CADCraft_Image_Lock  "] {
        let e = refused(&mut s, "properties.set", json!({ "handles": [h.hex()], "xdata": { app_name: null } }));
        assert!(e.to_ascii_uppercase().contains("IMAGEPOSITIONLOCK"), "the refusal names the lock command: {e}");
        assert!(locked(&s, h));
    }
    for groups in [json!([[1000, "v1:locked"], [1000, "v1:locked"]]), json!([[1000, "v1:other"]]), json!([])] {
        refused(&mut s, "properties.set", json!({ "handles": [h.hex()], "xdata": { app: groups } }));
        assert!(locked(&s, h));
    }
    let u = add_image(&mut s, (20.0, 0.0), false);
    refused(&mut s, "properties.set", json!({ "handles": [u.hex()], "xdata": { app: [[1000, "v1:locked"]] } }));
    assert!(!locked(&s, u));
    // Another application's data, common properties, and writing the same lock data back are allowed.
    let r = s
        .execute("properties.set", &json!({ "handles": [h.hex()], "color": 3, "xdata": { "ACME_TAGS": [[1000, "D-07"]] } }))
        .expect("another application and a common property stay allowed");
    assert_eq!(r["changed"], json!(1));
    assert!(locked(&s, h));
    assert_eq!(image_of(&s, h), placed);
    let props = s.execute("properties", &json!({ "handles": [h.hex()] })).unwrap();
    let xdata = props["objects"][0]["xdata"].clone();
    assert_eq!(xdata[app], json!([[1000, "v1:locked"]]));
    s.execute("properties.set", &json!({ "handles": [h.hex()], "xdata": xdata })).expect("same lock data back is allowed");
    assert!(locked(&s, h));
    // A mixed refused call changes neither colour, layer, other xdata nor creates a layer.
    let before = s.doc().unwrap().entity(h).unwrap().common.clone();
    refused(
        &mut s,
        "properties.set",
        json!({ "handles": [h.hex()], "color": 1, "layer": "NEW_LAYER", "xdata": { app: null, "ACME_TAGS": [[1000, "D-08"]] } }),
    );
    let after = s.doc().unwrap().entity(h).unwrap().common.clone();
    assert_eq!((after.color, after.layer, after.xdata), (before.color, before.layer, before.xdata));
    assert!(s.doc().unwrap().layer("NEW_LAYER").is_none());
}

#[test]
fn locked_picture_is_selected_exactly_as_main_selects_it() {
    hooks();
    let mut s = Session::new();
    let locked_img = add_image(&mut s, (0.0, 0.0), true);
    let mut unlocked = s.doc().unwrap().clone();
    unlocked.modify_entity(locked_img, |e| e.common.set_image_position_locked(false)).unwrap();
    // Main selects an image on its frame; the lock changes none of the point or window answers.
    for p in [Vec2::new(8.0, 2.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 2.0)] {
        let a = select::pick(s.doc().unwrap(), &Space::Model, p, 0.01);
        let b = select::pick(&unlocked, &Space::Model, p, 0.01);
        assert_eq!(a, b, "the lock changes selection at {p:?}");
    }
    assert_eq!(select::pick(s.doc().unwrap(), &Space::Model, Vec2::new(8.0, 2.0), 0.01), Some(locked_img));
    let bx = cadcraft_geom::Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(10.0, 6.0));
    assert_eq!(select::select_window(s.doc().unwrap(), &Space::Model, bx, false), vec![locked_img]);
    // A block reference holding a locked image keeps main's ordinary selection too.
    let mut s = Session::new();
    let (_, ins) = block_with_image(&mut s, true);
    let mut unlocked = s.doc().unwrap().clone();
    Arc::make_mut(unlocked.blocks.get_mut("TITLE").unwrap()).entities.modify(Handle(0x700), |e| e.common.set_image_position_locked(false));
    for p in [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(20.0, 20.0)] {
        assert_eq!(
            select::pick(s.doc().unwrap(), &Space::Model, p, 0.01),
            select::pick(&unlocked, &Space::Model, p, 0.01),
            "the lock changes no block-reference pick at {p:?}"
        );
    }
    assert_eq!(
        select::select_window(s.doc().unwrap(), &Space::Model, cadcraft_geom::Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(9.0, 5.0)), false),
        vec![ins]
    );
}

#[test]
fn block_editors_and_refedit_keep_lock_and_placement_and_query_works_by_handle_or_block() {
    hooks();
    let mut s = Session::new();
    let (leaf, ins) = block_with_image(&mut s, true);
    let placed = block_image(&s, leaf);
    let r = s.execute("imagepositionlock", &json!({ "handle": leaf.hex(), "block": "TITLE" })).unwrap();
    assert_eq!(r["locked"], json!(true));
    s.execute("bedit", &json!({ "name": "TITLE" })).unwrap();
    refused(&mut s, "move", json!({ "handles": [leaf.hex()], "delta": [1, 1] }));
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.execute("bedit", &json!({ "name": "TITLE" })).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    assert!(locked(&s, leaf));
    assert_eq!(block_image(&s, leaf), placed, "BEDIT/BSAVE kept the local placement");
    s.execute("refedit", &json!({ "handle": ins.hex() })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert!(locked(&s, leaf));
    assert_eq!(block_image(&s, leaf), placed, "REFEDIT/REFCLOSE kept the local placement");
    // Unlocking through either the block name or the working copy is one undoable action.
    s.execute("refedit", &json!({ "handle": ins.hex() })).unwrap();
    let copy = s.doc().unwrap().refedit.as_ref().unwrap().items.iter().find(|i| i.source == Some(leaf)).unwrap().copy;
    set_lock(&mut s, copy, false);
    s.execute("move", &json!({ "handles": [copy.hex()], "delta": [10, 0] })).unwrap();
    set_lock(&mut s, copy, true);
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert!(locked(&s, leaf));
    assert_eq!(block_image(&s, leaf).insert, Vec3::new(10.0, 0.0, 0.0), "an authorized move saves in the definition");
}

#[test]
fn imlock_refuses_a_block_that_is_not_a_string_and_changes_nothing() {
    hooks();
    let mut s = Session::new();
    let h = add_image(&mut s, (0.0, 0.0), false);
    let before = s.state().unwrap().doc.clone();
    let history = stacks(&s);
    let by_handle = json!({ "handle": h.hex(), "block": 123, "locked": true });
    s.set_selection(vec![h]);
    let by_selection = json!({ "block": ["TITLE"], "locked": true });
    for params in [by_handle, by_selection] {
        let e = s.execute("imagepositionlock", &params).expect_err("a non-string block is refused").to_string();
        assert!(e.contains("`block`"), "the refusal names the parameter: {e}");
        assert!(!locked(&s, h), "{params}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "{params} changed the drawing");
        assert_eq!(stacks(&s), history, "{params} changed history");
    }
}

#[test]
fn imlock_refuses_an_image_without_room_for_the_lock_and_one_it_locks_stays_locked() {
    hooks();
    let mut s = Session::new();
    // An image with `n` groups of another application.
    let mut add = |n: usize| {
        let (mut common, kind) = image((0.0, 0.0), false);
        common.xdata = vec![RawTag { code: 1070, value: "1".into() }; n];
        common.xdata[0] = RawTag { code: 1001, value: "PUT_ACME".into() };
        s.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap()
    };
    let max = cadcraft_engine::doc::MAX_XDATA_GROUPS;
    let (room, full, fuller) = (add(max - 2), add(max - 1), add(max));
    let before = s.state().unwrap().doc.clone();
    s.set_selection(vec![room, full, fuller]);
    for (params, named) in [(json!({ "locked": true }), vec![full, fuller]), (json!({ "handle": full.hex(), "locked": true }), vec![full])] {
        let e = s.execute("imagepositionlock", &params).expect_err("no room for the lock").to_string();
        assert!(e.contains("xdata") && named.iter().all(|h| e.contains(&h.hex())), "{e}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "{params} changed the drawing");
    }

    set_lock(&mut s, room, true);
    for name in ["x.dxf", "x.dwg"] {
        let bytes = cadcraft_io::write(s.doc().unwrap(), name).unwrap();
        let back = cadcraft_io::read(&bytes, name).unwrap();
        assert!(back.entity(room).unwrap().common.image_position_locked(), "{name}");
    }
}

#[test]
fn imlock_refuses_host_layout_image_during_bedit_and_keeps_block_and_current_drawing_edits() {
    hooks();
    let mut s = Session::new();
    let (leaf, _) = block_with_image(&mut s, false);
    let (common, kind) = image((10.0, 20.0), false);
    let layout_img = s.doc_mut().unwrap().add(&Space::Paper("Layout1".into()), common, kind).unwrap();

    // While BEDIT edits a block definition, host layouts are restored on BSAVE/BCLOSE, so
    // changing a host layout image's lock must be refused without altering state or history.
    s.execute("bedit", &json!({ "name": "TITLE" })).unwrap();
    let before = s.state().unwrap().doc.clone();
    let history = stacks(&s);
    let e = s
        .execute("imagepositionlock", &json!({ "handle": layout_img.hex(), "locked": true }))
        .expect_err("host layout image lock change must be refused during BEDIT")
        .to_string();
    assert!(e.contains("BCLOSE"), "refusal tells the user to close the Block Editor: {e}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "refused IMLOCK changed the drawing");
    assert_eq!(stacks(&s), history, "refused IMLOCK changed history");
    assert_eq!(query(&mut s, layout_img)["locked"], json!(false), "read-only query still reports state");

    // Locking the image inside the edited block still succeeds and survives BSAVE + BCLOSE.
    let r = s.execute("imagepositionlock", &json!({ "handle": leaf.hex(), "locked": true })).unwrap();
    assert_eq!((r["locked"].clone(), r["changed"].clone()), (json!(true), json!(true)));
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert!(locked(&s, leaf), "edited block image kept its lock after BCLOSE");
    assert!(!locked(&s, layout_img), "host layout image stayed unlocked after BCLOSE");

    // Once BEDIT is closed, locking the layout image succeeds; in BEDIT <Current Drawing>
    // (where BSAVE keeps layouts), changing its lock also succeeds and survives BCLOSE.
    let r = set_lock(&mut s, layout_img, true);
    assert_eq!((r["locked"].clone(), r["changed"].clone()), (json!(true), json!(true)));
    assert!(locked(&s, layout_img));
    s.execute("bedit", &json!({ "name": "<Current Drawing>" })).unwrap();
    let r = set_lock(&mut s, layout_img, false);
    assert_eq!((r["locked"].clone(), r["changed"].clone()), (json!(false), json!(true)));
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert!(!locked(&s, layout_img), "BEDIT <Current Drawing> keeps layout lock edits on save");
}
