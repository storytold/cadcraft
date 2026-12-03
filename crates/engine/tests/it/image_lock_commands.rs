//! Command-level rules of the raster picture position lock.
//!
//! Each command that can move an existing picture refuses for itself. These tests drive real
//! commands and check that deletion, copy and editor paths behave as they do without a locked picture,
//! and that a refusal leaves no trace.

use std::sync::Arc;

use cadcraft_engine::Input;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Image, Insert, Line, Raster, Solid, Space};
use cadcraft_engine::select;
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

/// A 4 x 2 picture at `at`.
fn image(at: (f64, f64), locked: bool) -> (Common, EntityKind) {
    let mut common = Common::default();
    common.set_image_position_locked(locked);
    let kind = EntityKind::Image(Image {
        insert: Vec3::new(at.0, at.1, 0.0),
        u: Vec3::new(2.0, 0.0, 0.0),
        v: Vec3::new(0.0, 2.0, 0.0),
        size: Vec2::new(4.0, 2.0),
        ..Image::default()
    });
    (common, kind)
}

fn add_image(s: &mut Session, at: (f64, f64), locked: bool) -> Handle {
    let (common, kind) = image(at, locked);
    s.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap()
}

/// The picture's common properties wherever its store is: model, a layout, or a block definition.
fn common_of(s: &Session, h: Handle) -> Option<Common> {
    let d = s.doc().unwrap();
    if let Some(e) = d.model.get(h).or_else(|| d.layouts.iter().find_map(|l| l.entities.get(h))) {
        return Some(e.common.clone());
    }
    d.blocks.values().find_map(|b| b.entities.get(h)).map(|e| e.common.clone())
}

fn is_locked(s: &Session, h: Handle) -> bool {
    common_of(s, h).is_some_and(|c| c.image_position_locked())
}

fn stacks(s: &Session) -> (usize, usize) {
    let st = s.state().unwrap();
    (st.undo.len(), st.redo.len())
}

/// All handles in every store, for a duplicate-handle check.
fn all_handles(s: &Session) -> Vec<Handle> {
    let d = s.doc().unwrap();
    let mut out: Vec<Handle> = d.model.handles().to_vec();
    for l in &d.layouts {
        out.extend(l.entities.handles().iter().copied());
    }
    for b in d.blocks.values() {
        out.extend(b.entities.handles().iter().copied());
    }
    out
}

/// A session with block `name` holding the locked picture (handle 0x700), a line (0x701) and a
/// reference. Returns the session, the picture handle and the reference handle.
fn block_session(name: &str, locked: bool) -> (Session, Handle, Handle) {
    let mut s = Session::new();
    let (common, kind) = image((0.0, 0.0), locked);
    let leaf = Handle(0x700);
    let mut b = Block::new(name);
    b.entities.push(Entity { handle: leaf, common, kind });
    b.entities.push(Entity::new(Handle(0x701), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })));
    let d = s.doc_mut().unwrap();
    d.blocks.insert(name.into(), Arc::new(b));
    let ins = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: name.into(), ..Default::default() })).unwrap();
    // The fixed block handles are below the seed, so an OOPS may return them.
    d.handseed = 0x800;
    (s, leaf, ins)
}

/// Run `cmd` expecting a locked-picture refusal that changes nothing at all: the same drawing
/// object, handle seed, selection, dirty state and both history stacks. The drawing had an OOPS
/// record and a clipboard entry before, and both still answer afterwards.
fn refused_clean(s: &mut Session, cmd: &str, params: Value) -> String {
    let erased = s.execute("line", &json!({"points": [[100.0, 100.0], [110.0, 100.0]]})).unwrap();
    let erased = Handle::parse_hex(erased["handles"][0].as_str().unwrap()).unwrap();
    s.execute("erase", &json!({"handles": [erased.hex()]})).unwrap();
    let copied = s.execute("line", &json!({"points": [[120.0, 120.0], [130.0, 120.0]]})).unwrap();
    let copied = Handle::parse_hex(copied["handles"][0].as_str().unwrap()).unwrap();
    s.execute("copyclip", &json!({"handles": [copied.hex()]})).unwrap();

    let before = s.state().unwrap().doc.clone();
    let seed = before.handseed;
    let selection = s.selection();
    let dirty = s.state().unwrap().is_dirty();
    let (undo, redo) = stacks(s);
    let e = s.execute(cmd, &params).expect_err(cmd).to_string();
    assert!(e.to_lowercase().contains("locked"), "{cmd}: {e}");

    let st = s.state().unwrap();
    assert!(Arc::ptr_eq(&before, &st.doc), "{cmd} changed the drawing");
    assert_eq!(st.doc.handseed, seed, "{cmd} allocated a handle");
    assert_eq!(s.selection(), selection, "{cmd} changed the selection");
    assert_eq!((st.undo.len(), st.redo.len()), (undo, redo), "{cmd} changed history");
    assert_eq!(st.is_dirty(), dirty, "{cmd} changed the dirty state");
    // The refusal kept the OOPS record and the clipboard.
    let lines_before = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
    s.execute("oops", &json!({})).unwrap();
    assert!(s.doc().unwrap().entity(erased).is_some(), "{cmd} replaced the OOPS record");
    s.execute("pasteclip", &json!({"at": [200.0, 200.0]})).unwrap();
    let pasted = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
    assert_eq!(pasted, lines_before + 2, "{cmd} replaced the clipboard with something that is not the copied line");
    e
}

// ---------------- deletion and store recovery ----------------

/// PURGE after BSAVEAS deletes the unused source definition; the copy keeps its picture.
#[test]
fn purge_after_bsaveas_deletes_the_unused_source() {
    for locked in [true, false] {
        let mut s = Session::new();
        let (common, kind) = image((0.0, 0.0), locked);
        let leaf = Handle(0x700);
        let mut b = Block::new("PURGE_SOURCE");
        b.entities.push(Entity { handle: leaf, common, kind });
        b.entities.push(Entity::new(Handle(0x701), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })));
        s.doc_mut().unwrap().blocks.insert("PURGE_SOURCE".into(), Arc::new(b));
        s.execute("bedit", &json!({"name": "PURGE_SOURCE"})).unwrap();
        s.execute("bsaveas", &json!({"name": "PURGE_COPY"})).unwrap();
        s.execute("bclose", &json!({"save": false})).unwrap();
        s.execute("insert", &json!({"name": "PURGE_COPY", "at": [20.0, 0.0]})).unwrap();
        s.execute("purge", &json!({"type": "blocks", "names": "PURGE_SOURCE"})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.block("PURGE_SOURCE").is_none(), "the unused source is gone (locked={locked})");
        assert!(d.block("PURGE_COPY").unwrap().entities.get(leaf).is_some(), "the copy keeps the picture (locked={locked})");
    }
}

/// ERASE in the Block Editor deletes a locked picture; the remaining line keeps the block.
#[test]
fn block_editor_erase_of_a_locked_picture_is_allowed() {
    for locked in [true, false] {
        let mut s = Session::new();
        let (common, kind) = image((0.0, 0.0), locked);
        let leaf = Handle(0x700);
        let mut b = Block::new("PURGE_SOURCE");
        b.entities.push(Entity { handle: leaf, common, kind });
        b.entities.push(Entity::new(Handle(0x701), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })));
        s.doc_mut().unwrap().blocks.insert("PURGE_SOURCE".into(), Arc::new(b));
        s.execute("bedit", &json!({"name": "PURGE_SOURCE"})).unwrap();
        s.execute("erase", &json!({"handles": [leaf.hex()]})).unwrap();
        assert!(s.doc().unwrap().model.get(leaf).is_none(), "the picture left the editor model (locked={locked})");
        s.execute("bclose", &json!({"save": true})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.block("PURGE_SOURCE").unwrap().entities.get(leaf).is_none(), "the picture left the definition (locked={locked})");
        assert!(d.block("PURGE_SOURCE").unwrap().entities.get(Handle(0x701)).is_some(), "the line remains");
    }
}

/// LAYDEL in the Block Editor deletes a locked picture and its layer.
#[test]
fn block_editor_laydel_deletes_a_locked_picture() {
    for locked in [true, false] {
        let (mut s, leaf, _) = block_session("BEDIT_BLOCK", locked);
        s.doc_mut().unwrap().ensure_layer("PIC");
        s.execute("bedit", &json!({"name": "BEDIT_BLOCK"})).unwrap();
        s.execute("properties.set", &json!({"handles": [leaf.hex()], "layer": "PIC"})).unwrap();
        s.execute("laydel", &json!({"names": ["PIC"]})).unwrap();
        assert!(s.doc().unwrap().model.get(leaf).is_none(), "the picture left the editor model (locked={locked})");
        s.execute("bclose", &json!({"save": true})).unwrap();
        assert!(s.doc().unwrap().block("BEDIT_BLOCK").unwrap().entities.get(leaf).is_none(), "the picture left the definition (locked={locked})");
    }
}

/// OOPS after an editor erase of the line and then of the locked picture restores the
/// picture, exactly as without the lock: the second erase replaced the record.
#[test]
fn oops_after_editor_erases_behaves_as_before_the_lock() {
    for locked in [true, false] {
        let (mut s, leaf, _) = block_session("BEDIT_MISTAKE", locked);
        s.execute("bedit", &json!({"name": "BEDIT_MISTAKE"})).unwrap();
        s.execute("erase", &json!({"handles": [Handle(0x701).hex()]})).unwrap();
        s.execute("erase", &json!({"handles": [leaf.hex()]})).unwrap();
        s.execute("oops", &json!({})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.model.get(leaf).is_some(), "OOPS brings the last erased object back (locked={locked})");
        assert!(d.model.get(Handle(0x701)).is_none(), "and not the earlier one");
    }
}

/// AUDIT repairs the duplicate handles a BSAVEAS copy leaves, picture included.
#[test]
fn audit_repairs_handles_after_a_bsaveas_copy() {
    for locked in [true, false] {
        let (mut s, _, _) = block_session("AUDIT_B", locked);
        s.execute("bedit", &json!({"name": "AUDIT_B"})).unwrap();
        s.execute("bsaveas", &json!({"name": "AUDIT_C"})).unwrap();
        s.execute("bclose", &json!({"save": false})).unwrap();
        let r = s.execute("audit", &json!({"fix": true})).unwrap();
        assert!(r["errors"].as_u64().unwrap_or(0) > 0, "the duplicate handles are found (locked={locked}): {r}");
        assert!(r["fixed"].as_u64().unwrap_or(0) >= 2, "the picture and the line are repaired (locked={locked}): {r}");
        let mut hs = all_handles(&s);
        let n = hs.len();
        hs.sort_by_key(|h| h.0);
        hs.dedup();
        assert_eq!(hs.len(), n, "no duplicate handle remains (locked={locked})");
    }
}

// ---------------- transfer refusals ----------------

/// BLOCK Convert moves the selection into the definition, so a directly selected locked picture is
/// refused before anything changes. Retain only copies and stays allowed.
#[test]
fn block_convert_and_delete_refuse_but_retain_copies() {
    for keep in ["convert", "delete"] {
        let mut s = Session::new();
        let leaf = add_image(&mut s, (0.0, 0.0), true);
        refused_clean(&mut s, "block", json!({"name": "BLK", "base": [0.0, 0.0], "handles": [leaf.hex()], "keep": keep}));
        assert!(s.doc().unwrap().blocks.is_empty(), "no definition was made with keep={keep}");
        assert!(s.doc().unwrap().entity(leaf).is_some());
    }
    // Retain copies the picture into the definition and leaves the locked original in model space.
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), true);
    s.execute("block", &json!({"name": "BLK", "base": [0.0, 0.0], "handles": [leaf.hex()], "keep": "retain"})).unwrap();
    assert!(s.doc().unwrap().entity(leaf).is_some());
    assert!(is_locked(&s, leaf));
    assert!(s.doc().unwrap().block("BLK").unwrap().entities.iter().any(|e| matches!(e.kind, EntityKind::Image(_))));
}

#[test]
fn typed_block_forms_refuse_a_locked_picture() {
    for cmd in ["block", "-block"] {
        let mut s = Session::new();
        let leaf = add_image(&mut s, (0.0, 0.0), true);
        s.cmdline(cmd).unwrap();
        s.cmdline("TYPEDB").unwrap();
        s.cmdline("0,0").unwrap();
        s.input(Input::Pick(vec![leaf])).unwrap();
        let _ = s.input(Input::Enter);
        assert!(s.doc().unwrap().blocks.is_empty(), "{cmd} made a definition");
        assert!(s.doc().unwrap().entity(leaf).is_some(), "{cmd} removed the picture");
        assert!(is_locked(&s, leaf));
    }
}

#[test]
fn an_unlocked_picture_still_goes_into_a_block() {
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), false);
    s.execute("block", &json!({"name": "BLK", "base": [0.0, 0.0], "handles": [leaf.hex()], "keep": "convert"})).unwrap();
    assert!(s.doc().unwrap().entity(leaf).is_none());
    let b = s.doc().unwrap().block("BLK").unwrap().clone();
    assert!(b.entities.iter().any(|e| matches!(e.kind, EntityKind::Image(_))), "the picture is in the block");
}

/// Associative arrays move their sources into a definition; separate arrays only copy.
#[test]
fn associative_arrays_refuse_but_separate_copies_are_allowed() {
    let shapes =
        [("arrayrect", json!({"rows": 1, "cols": 2, "colSpacing": 15.0})), ("arraypolar", json!({"center": [0.0, 0.0], "count": 3, "angle": 360.0}))];
    for (cmd, mut p) in shapes {
        let mut s = Session::new();
        let leaf = add_image(&mut s, (0.0, 0.0), true);
        p["handles"] = json!([leaf.hex()]);
        refused_clean(&mut s, cmd, p);
        assert!(s.doc().unwrap().entity(leaf).is_some(), "{cmd} moved the picture");
    }
    // ARRAY with a rectangular type reaches the same creation path.
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), true);
    refused_clean(&mut s, "array", json!({"type": "rectangular", "handles": [leaf.hex()], "rows": 1, "cols": 2, "colSpacing": 15.0}));

    // A separate array keeps the source and makes copies.
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), true);
    s.execute("arrayrect", &json!({"handles": [leaf.hex()], "rows": 1, "cols": 2, "colSpacing": 15.0, "associative": false})).unwrap();
    assert!(s.doc().unwrap().entity(leaf).is_some(), "a separate array does not move the source");
    assert!(is_locked(&s, leaf));
}

#[test]
fn typed_array_refuses_a_locked_picture() {
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), true);
    s.cmdline("arrayrect").unwrap();
    s.input(Input::Pick(vec![leaf])).unwrap();
    s.input(Input::Enter).unwrap();
    let _ = s.input(Input::Enter); // eXit keeps the defaults
    assert!(s.doc().unwrap().entity(leaf).is_some(), "the typed array moved the picture");
    assert!(is_locked(&s, leaf));
    assert!(s.doc().unwrap().blocks.keys().all(|k| !k.starts_with("*U")), "no source or array definition was made");
}

#[test]
fn an_unlocked_picture_still_goes_into_an_associative_array() {
    let mut s = Session::new();
    let leaf = add_image(&mut s, (0.0, 0.0), false);
    let r = s.execute("arrayrect", &json!({"handles": [leaf.hex()], "rows": 1, "cols": 2, "colSpacing": 15.0})).unwrap();
    assert!(r["associative"].as_bool().unwrap_or(false));
    assert!(s.doc().unwrap().entity(leaf).is_none(), "the source moved into the array");
}

/// A block reference whose definition holds a locked picture is a parent and may go into a block
/// or an associative array.
#[test]
fn a_parent_reference_may_go_into_a_block_and_an_array() {
    let mut s = Session::new();
    let (_, reference) = {
        let (common, kind) = image((0.0, 0.0), true);
        let mut b = Block::new("CHILD");
        b.entities.push(Entity { handle: Handle(0x800), common, kind });
        let d = s.doc_mut().unwrap();
        d.blocks.insert("CHILD".into(), Arc::new(b));
        let r = d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "CHILD".into(), ..Default::default() })).unwrap();
        (Handle(0x800), r)
    };
    s.execute("block", &json!({"name": "PARENT", "base": [0.0, 0.0], "handles": [reference.hex()], "keep": "retain"})).unwrap();
    assert!(s.doc().unwrap().block("PARENT").unwrap().entities.iter().any(|e| matches!(e.kind, EntityKind::Insert(_))));

    let mut s = Session::new();
    let reference = {
        let (common, kind) = image((0.0, 0.0), true);
        let mut b = Block::new("CHILD");
        b.entities.push(Entity { handle: Handle(0x800), common, kind });
        let d = s.doc_mut().unwrap();
        d.blocks.insert("CHILD".into(), Arc::new(b));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "CHILD".into(), ..Default::default() })).unwrap()
    };
    s.execute("arrayrect", &json!({"handles": [reference.hex()], "rows": 1, "cols": 2, "colSpacing": 15.0})).unwrap();
    assert!(s.doc().unwrap().entity(reference).is_none(), "the parent reference moved into the array");
}

/// REFSET refuses to add a locked host picture to the working set, atomically; an unlocked
/// one and a parent reference still go in.
#[test]
fn refset_add_refuses_a_locked_picture() {
    for typed in [false, true] {
        let mut s = Session::new();
        let line = s.execute("line", &json!({"points": [[20.0, 0.0], [30.0, 0.0]]})).unwrap();
        let line = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
        let leaf = add_image(&mut s, (0.0, 0.0), true);
        s.execute("block", &json!({"name": "EDITED_BLOCK", "base": [20.0, 0.0], "handles": [line.hex()]})).unwrap();
        s.execute("refedit", &json!({"name": "EDITED_BLOCK"})).unwrap();
        let before = s.state().unwrap().doc.clone();
        let items = before.refedit.as_ref().unwrap().items.len();
        if typed {
            // A fresh command must not treat an earlier selection as its own.
            s.set_selection(Vec::new());
            s.cmdline("refset").unwrap();
            s.cmdline("add").unwrap();
            s.input(Input::Pick(vec![leaf])).unwrap();
            let selection = s.selection();
            let log_at = s.log.len();
            s.input(Input::Enter).unwrap();
            assert!(
                s.log[log_at..].iter().any(|l| l.to_lowercase().contains("locked")),
                "the typed refusal reports the lock: {:?}",
                &s.log[log_at..]
            );
            assert_eq!(s.selection(), selection, "the refusal changed the selection");
            // The command is still at its prompt after the refused step; leave it.
            let _ = s.input(Input::Cancel);
        } else {
            let e = s.execute("refset", &json!({"add": [leaf.hex()]})).expect_err("refset").to_string();
            assert!(e.to_lowercase().contains("locked"), "{e}");
        }
        let st = s.state().unwrap();
        assert!(Arc::ptr_eq(&before, &st.doc), "the refused REFSET changed the drawing (typed={typed})");
        assert_eq!(st.doc.refedit.as_ref().unwrap().items.len(), items, "the working set changed (typed={typed})");
        assert!(st.doc.entity(leaf).is_some());
        assert!(is_locked(&s, leaf));
        assert_eq!(st.doc.handseed, before.handseed, "the refused REFSET allocated a handle (typed={typed})");
        s.execute("refclose", &json!({"save": false})).unwrap();
    }

    // Unlocked: the picture joins the working set and REFCLOSE moves it into the block.
    let mut s = Session::new();
    let line = s.execute("line", &json!({"points": [[20.0, 0.0], [30.0, 0.0]]})).unwrap();
    let line = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    let leaf = add_image(&mut s, (0.0, 0.0), false);
    s.execute("block", &json!({"name": "EDITED_BLOCK", "base": [20.0, 0.0], "handles": [line.hex()]})).unwrap();
    s.execute("refedit", &json!({"name": "EDITED_BLOCK"})).unwrap();
    s.execute("refset", &json!({"add": [leaf.hex()]})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert!(s.doc().unwrap().entity(leaf).is_none(), "the added picture left model space");
    assert!(
        s.doc().unwrap().block("EDITED_BLOCK").unwrap().entities.iter().any(|e| matches!(e.kind, EntityKind::Image(_))),
        "and joined the definition"
    );
}

/// REFSET adds an unlocked host picture; locking it in the working set must not let REFCLOSE Save
/// move it into the definition, where it would change owning space and handle under its lock. The
/// refusal comes before either change and leaves the edit, the drawing, its unsaved state and both
/// histories exactly as they were; unlocking first lets the same save through.
#[test]
fn refclose_save_refuses_an_imported_picture_locked_during_the_edit() {
    let mut s = Session::new();
    let line = s.execute("line", &json!({"points": [[20.0, 0.0], [30.0, 0.0]]})).unwrap();
    let line = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    let leaf = add_image(&mut s, (0.0, 0.0), false);
    s.execute("block", &json!({"name": "EDITED_BLOCK", "base": [20.0, 0.0], "handles": [line.hex()]})).unwrap();
    s.execute("refedit", &json!({"name": "EDITED_BLOCK"})).unwrap();
    s.execute("refset", &json!({"add": [leaf.hex()]})).unwrap();
    s.execute("imagepositionlock", &json!({"handle": leaf.hex(), "locked": true})).unwrap();
    assert!(is_locked(&s, leaf));
    let locked = s.state().unwrap().doc.clone();
    let (undo, redo) = stacks(&s);
    let dirty = s.state().unwrap().is_dirty();
    let e = s.execute("refclose", &json!({"save": true})).expect_err("refclose").to_string();
    assert!(e.to_lowercase().contains("locked"), "{e}");
    assert!(e.contains("not saved"), "the message says the edit is still open: {e}");
    let st = s.state().unwrap();
    assert!(Arc::ptr_eq(&locked, &st.doc), "the refused save changed the drawing");
    assert!(st.doc.refedit.is_some(), "the edit stays active");
    assert_eq!(st.doc.model.len(), locked.model.len(), "the picture did not leave its space");
    assert!(st.doc.entity(leaf).is_some(), "the picture is still in model space");
    assert!(
        st.doc.block("EDITED_BLOCK").unwrap().entities.iter().all(|x| !matches!(x.kind, EntityKind::Image(_))),
        "and did not enter the definition"
    );
    assert_eq!(st.doc.handseed, locked.handseed, "no definition handle was taken");
    assert_eq!((st.undo.len(), st.redo.len()), (undo, redo), "both histories are unchanged");
    assert_eq!(st.is_dirty(), dirty, "the unsaved state is unchanged");
    // Unlocking makes the same edit saveable, and the picture then moves into the definition.
    s.execute("imagepositionlock", &json!({"handle": leaf.hex(), "locked": false})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert!(s.doc().unwrap().entity(leaf).is_none(), "the unlocked picture left model space");
    let moved = s.doc().unwrap().block("EDITED_BLOCK").unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).unwrap();
    assert!(!moved.common.image_position_locked(), "and joined the definition unlocked");
}

/// The other side of the same rule: a picture the edit itself created has no earlier space to
/// leave, so locking it and saving moves it into the definition.
#[test]
fn refclose_save_transfers_a_new_picture_the_edit_created_and_locked() {
    let mut s = Session::new();
    let line = s.execute("line", &json!({"points": [[20.0, 0.0], [30.0, 0.0]]})).unwrap();
    let line = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    s.execute("block", &json!({"name": "EDITED_BLOCK", "base": [20.0, 0.0], "handles": [line.hex()]})).unwrap();
    s.execute("refedit", &json!({"name": "EDITED_BLOCK"})).unwrap();
    s.doc_mut().unwrap().rasters.insert("gen/new.png", Arc::new(Raster::new(2, 2, vec![255; 16]).unwrap()));
    let r = s.execute("imageattach", &json!({"path": "gen/new.png", "at": [0.0, 0.0], "width": 4.0})).unwrap();
    let added = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    assert!(
        s.doc().unwrap().refedit.as_ref().unwrap().items.iter().any(|i| i.copy == added && i.source.is_none()),
        "the editor's new picture joins the working set"
    );
    s.execute("imagepositionlock", &json!({"handle": added.hex(), "locked": true})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert!(s.doc().unwrap().entity(added).is_none(), "the new picture left its creation space");
    let moved = s.doc().unwrap().block("EDITED_BLOCK").unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).unwrap();
    assert!(moved.common.image_position_locked(), "it keeps the lock it was given in the edit");
}

// ---------------- linked drawings ----------------

#[test]
fn an_xref_pictures_lock_is_refused_in_the_host() {
    let mut s = Session::new();
    // An xref definition and a dependent definition, each holding a locked picture.
    let (common, kind) = image((0.0, 0.0), true);
    let mut x = Block::new("LINKED");
    x.xref_path = Some("linked.dxf".into());
    x.entities.push(Entity { handle: Handle(0x900), common, kind });
    let (common, kind) = image((20.0, 0.0), false);
    let mut child = Block::new("LINKED|CHILD");
    child.entities.push(Entity { handle: Handle(0x901), common, kind });
    let d = s.doc_mut().unwrap();
    d.blocks.insert("LINKED".into(), Arc::new(x));
    d.blocks.insert("LINKED|CHILD".into(), Arc::new(child));

    // Queries work, and a request for the state the picture already has makes no history.
    for (h, block) in [(0x900u64, "LINKED"), (0x901, "LINKED|CHILD")] {
        let r = s.execute("imagepositionlock", &json!({"handle": Handle(h).hex(), "block": block})).unwrap();
        assert_eq!(r["locked"], json!(h == 0x900), "the query reports the state");
        let (undo, redo) = stacks(&s);
        let r = s.execute("imagepositionlock", &json!({"handle": Handle(h).hex(), "block": block, "locked": h == 0x900})).unwrap();
        assert_eq!(r["changed"], json!(false), "requesting the state it has changes nothing");
        assert_eq!(stacks(&s), (undo, redo), "and records no history");
        // The other state is a change and is refused with the linked-drawing message.
        let want = h != 0x900;
        let before = s.state().unwrap().doc.clone();
        let (undo, redo) = stacks(&s);
        let e =
            s.execute("imagepositionlock", &json!({"handle": Handle(h).hex(), "block": block, "locked": want})).expect_err("xref lock").to_string();
        assert!(e.contains("linked drawing") && e.contains("source drawing"), "{e}");
        let st = s.state().unwrap();
        assert!(Arc::ptr_eq(&before, &st.doc));
        assert_eq!((st.undo.len(), st.redo.len()), (undo, redo));
    }
}

#[test]
fn a_bound_xref_picture_can_be_locked() {
    let mut s = Session::new();
    let (common, kind) = image((0.0, 0.0), false);
    let mut bound = Block::new("LINKED$0$PART");
    bound.entities.push(Entity { handle: Handle(0x902), common, kind });
    s.doc_mut().unwrap().blocks.insert("LINKED$0$PART".into(), Arc::new(bound));
    let r = s.execute("imagepositionlock", &json!({"handle": Handle(0x902).hex(), "block": "LINKED$0$PART", "locked": true})).unwrap();
    assert_eq!(r["changed"], json!(true), "a bound xref is an ordinary block");
    assert!(is_locked(&s, Handle(0x902)));
}

// ---------------- array edit, LISP and clipboard ----------------

/// ARRAYEDIT Base copies the source with a fresh identity; it must not be read as a move.
#[test]
fn arrayedit_base_is_allowed() {
    for locked in [true, false] {
        let mut s = Session::new();
        let leaf = add_image(&mut s, (0.0, 0.0), false);
        let line = s.execute("line", &json!({"points": [[10.0, 0.0], [20.0, 0.0]]})).unwrap();
        let line = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
        let r = s.execute("arrayrect", &json!({"handles": [leaf.hex(), line.hex()], "rows": 1, "cols": 2, "colSpacing": 15.0})).unwrap();
        let array = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        // The array moved the picture into its source block; lock it there for this case.
        let (source, nested) = {
            let d = s.doc().unwrap();
            let p = d.array_params(d.entity(array).unwrap().as_ref()).unwrap();
            let b = d.block(&p.source).unwrap();
            let nested = b.entities.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).map(|e| e.handle).unwrap();
            (p.source.clone(), nested)
        };
        if locked {
            s.execute("imagepositionlock", &json!({"handle": nested.hex(), "block": source, "locked": true})).unwrap();
        }
        s.execute("arrayedit", &json!({"handle": array.hex(), "base": [3.0, 2.0]})).unwrap();
        assert!(s.doc().unwrap().entity(array).is_some());
        let now_source = {
            let d = s.doc().unwrap();
            d.array_params(d.entity(array).unwrap().as_ref()).unwrap().source.clone()
        };
        let now = s.doc().unwrap().block(&now_source).unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).unwrap().clone();
        assert_eq!(now.common.image_position_locked(), locked, "the picture keeps its lock state (locked={locked})");
    }
}

/// A LISP REFCLOSE saves a movement the drafter explicitly authorized before the routine.
#[test]
fn a_lisp_refclose_saves_an_authorized_edit() {
    for locked in [true, false] {
        let (mut s, leaf, _) = block_session("REFERENCE_BLOCK", locked);
        s.execute("refedit", &json!({"name": "REFERENCE_BLOCK"})).unwrap();
        let work = {
            let d = s.doc().unwrap();
            let r = d.refedit.as_ref().unwrap();
            r.items.iter().find(|i| i.source == Some(leaf)).map(|i| i.copy).unwrap()
        };
        if locked {
            s.execute("imagepositionlock", &json!({"handle": work.hex(), "locked": false})).unwrap();
        }
        s.execute("move", &json!({"handles": [work.hex()], "delta": [10.0, 0.0]})).unwrap();
        if locked {
            s.execute("imagepositionlock", &json!({"handle": work.hex(), "locked": true})).unwrap();
        }
        let r = s.execute("lisp", &json!({"code": "(command \"_.refclose\" \"_save\")"}));
        assert!(r.is_ok(), "the routine's REFCLOSE saves the authorized edit (locked={locked}): {r:?}");
        let d = s.doc().unwrap();
        let now = d.block("REFERENCE_BLOCK").unwrap().entities.get(leaf).unwrap();
        match &now.kind {
            EntityKind::Image(i) => assert_eq!(i.insert, Vec3::new(10.0, 0.0, 0.0), "the move was saved (locked={locked})"),
            _ => panic!("not an image"),
        }
        if locked {
            assert!(now.common.image_position_locked(), "the picture is still locked (locked={locked})");
        }
    }
}

/// CUTCLIP of a locked picture in the editor cuts it (deletion is allowed), so the
/// following paste pastes the picture as it does without the lock.
#[test]
fn cutclip_of_a_locked_picture_cuts_and_pastes() {
    for locked in [true, false] {
        let (mut s, leaf, _) = block_session("CUT_BLOCK", locked);
        s.execute("bedit", &json!({"name": "CUT_BLOCK"})).unwrap();
        s.execute("copyclip", &json!({"handles": [Handle(0x701).hex()]})).unwrap();
        s.execute("cutclip", &json!({"handles": [leaf.hex()]})).unwrap();
        assert!(s.doc().unwrap().model.get(leaf).is_none(), "the cut removed the picture (locked={locked})");
        s.execute("pasteclip", &json!({"at": [50.0, 0.0]})).unwrap();
        let pasted = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Image(_))).count();
        assert_eq!(pasted, 1, "the paste brings the cut picture, not the earlier copied line (locked={locked})");
    }
}

// ---------------- the slanted window's capacity ----------------

/// A slanted octagon, which is simple and strictly convex.
fn octagon(hi: f64, top: f64) -> Vec<Vec2> {
    let (cx, cy) = ((hi - 4.0) / 2.0, (top - 4.0) / 2.0);
    vec![
        Vec2::new(-hi, cy - 1.0),
        Vec2::new(-hi / 2.0, -top),
        Vec2::new(cx, -top - 3.0),
        Vec2::new(hi * 1.5, -top / 2.0 - 3.0),
        Vec2::new(hi * 2.0, cy + 1.0),
        Vec2::new(hi * 1.4, top * 1.7),
        Vec2::new(cx + 1.0, top * 2.0),
        Vec2::new(-hi / 2.0 - 1.0, top * 1.5),
    ]
}

/// a slanted octagon around a reference with one locked picture and 60,000 filled squares
/// still selects it inside the unchanged work allowance.
#[test]
fn a_slanted_window_holds_60000_filled_squares_and_a_locked_picture() {
    let count = 60_000usize;
    let side = (count as f64).sqrt().ceil() as usize;
    let mut b = Block::new("FILLED_SQUARES_BLOCK");
    let (common, kind) = image((0.0, 0.0), true);
    b.entities.push(Entity { handle: Handle(0x900001), common, kind });
    for n in 0..count {
        let (x, y) = (10.0 + (n % side) as f64 * 2.0, (n / side) as f64 * 2.0);
        b.entities.push(Entity::new(
            Handle(0xa00000 + n as u64),
            EntityKind::Solid(Solid {
                corners: [Vec3::new(x, y, 0.0), Vec3::new(x + 1.0, y, 0.0), Vec3::new(x, y + 1.0, 0.0), Vec3::new(x + 1.0, y + 1.0, 0.0)],
            }),
        ));
    }
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    d.header.set_i64("IMAGEFRAME", 0);
    d.blocks.insert("FILLED_SQUARES_BLOCK".into(), Arc::new(b));
    let h =
        d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "FILLED_SQUARES_BLOCK".into(), ..Default::default() })).unwrap();
    let hi = 10.0 + side as f64 * 2.0 + 4.0;
    let top = side as f64 * 2.0 + 4.0;
    let window = octagon(hi, top);
    assert_eq!(
        select::select_polygon(s.doc().unwrap(), &Space::Model, &window, false),
        vec![h],
        "a complete enclosure that selected without the lock must still select"
    );
}

// ---------------- dynamic blocks and LISP ----------------

/// A dynamic block action may move a locked picture inside its own reference. The
/// parent placement stays fixed; only the local picture placement changes.
#[test]
fn a_dynamic_action_moves_a_locked_picture_inside_its_reference() {
    let src = include_str!("../../../io/tests/data/dynblock_door.txt");
    let text: String = src
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (c, v) = l.split_once(' ').unwrap_or((l, ""));
            format!("{c}\n{v}\n")
        })
        .collect();
    let mut d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let (common, kind) = image((36.0, 0.0), true);
    let b = Arc::make_mut(d.blocks.get_mut("Door").unwrap());
    b.entities.modify(Handle(0x30), |e| *e = Entity { handle: Handle(0x30), common, kind });
    let mut s = Session::empty();
    s.open_drawing(d, "dynamic", None);
    let r = s.execute("insert", &json!({"name": "Door", "at": [100.0, 0.0]})).unwrap();
    let reference = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let before = picture_in_reference(s.doc().unwrap(), reference);
    s.execute("blocks.reference.set", &json!({"handle": reference.hex(), "name": "Width", "value": 30})).unwrap();
    let after = picture_in_reference(s.doc().unwrap(), reference);
    assert_eq!(before.map(|(_, i, l)| (i.insert.x, l)), Some((36.0, true)), "the fixture starts at local 36, locked");
    assert_eq!(after.map(|(_, i, l)| (i.insert.x, l)), Some((30.0, true)), "the action moved it six units, still locked");
}

/// The one picture reachable from a reference, with its lock state.
fn picture_in_reference(d: &Drawing, reference: Handle) -> Option<(Handle, Image, bool)> {
    fn walk(d: &Drawing, name: &str, depth: usize) -> Option<(Handle, Image, bool)> {
        if depth > 8 {
            return None;
        }
        let b = d.block(name)?;
        for e in b.entities.iter() {
            match &e.kind {
                EntityKind::Image(i) => return Some((e.handle, i.clone(), e.common.image_position_locked())),
                EntityKind::Insert(i) => {
                    if let Some(found) = walk(d, &i.block, depth + 1) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }
    let e = d.entity(reference)?;
    let EntityKind::Insert(i) = &e.kind else { return None };
    walk(d, &i.block, 0)
}

/// A refused step inside a routine is refused alone. Earlier steps stay, the message
/// is shown, and one Undo reverses the whole routine.
#[test]
fn a_refused_lisp_step_stands_alone_and_the_routine_is_one_undo() {
    let mut s = Session::new();
    let leaf = add_image(&mut s, (40.0, 0.0), true);
    let line = s.execute("line", &json!({"points": [[0.0, 0.0], [10.0, 0.0]]})).unwrap();
    let line = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    let code = format!(
        r#"(progn
             (command "_.move" (handent "{}") "" '(0 0) '(1 0))
             (command "_.move" (handent "{}") "" '(0 0) '(1 0))
             77)"#,
        line.hex(),
        leaf.hex()
    );
    let log_at = s.log.len();
    let (undo_before, _) = stacks(&s);
    let r = s.execute("lisp", &json!({"code": code})).unwrap();
    assert_eq!(r["value"], "77", "the refused step does not fail the routine: {r}");
    assert!(s.log[log_at..].iter().any(|l| l.to_lowercase().contains("locked")), "the refusal is shown: {:?}", &s.log[log_at..]);
    let d = s.doc().unwrap();
    assert_eq!(
        d.model.get(line).and_then(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.a.x),
            _ => None,
        }),
        Some(1.0),
        "the earlier step stands"
    );
    assert_eq!(
        d.model.get(leaf).and_then(|e| match &e.kind {
            EntityKind::Image(i) => Some(i.insert),
            _ => None,
        }),
        Some(Vec3::new(40.0, 0.0, 0.0)),
        "the locked picture did not move"
    );
    assert_eq!(stacks(&s).0, undo_before + 1, "the routine is one undo step");
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(
        s.doc().unwrap().model.get(line).and_then(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.a.x),
            _ => None,
        }),
        Some(0.0),
        "one Undo reverses the routine, earlier step included"
    );
}

/// One boundary of the transfer rule: an object on a locked layer is refused when the command
/// still moves it
/// into the block, and not refused when the command leaves it out.
#[test]
fn a_locked_layer_does_not_hide_or_invent_a_transfer() {
    let mut s = Session::new();
    s.doc_mut().unwrap().layers.push(cadcraft_engine::doc::Layer { name: "LOCKED".into(), locked: true, ..Default::default() });
    let (mut common, kind) = image((0.0, 0.0), true);
    common.layer = "LOCKED".into();
    let leaf = s.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap();

    // BLOCK Convert still moves it into the definition, so it must not slip through.
    refused_clean(&mut s, "block", json!({"name": "SAMPLE_LAYER", "base": [0.0, 0.0], "handles": [leaf.hex()]}));
    assert!(s.doc().unwrap().blocks.is_empty());

    // An associative array leaves a locked-layer object out, so it reports no lock refusal.
    let e = s.execute("arrayrect", &json!({"handles": [leaf.hex()], "rows": 1, "cols": 2, "colSpacing": 15.0})).expect_err("arrayrect").to_string();
    assert!(!e.contains("position of image"), "the left-out object is not a lock refusal: {e}");
    assert!(s.doc().unwrap().entity(leaf).is_some());

    // REFSET Add does not consult layer locks, so it would move the picture into the definition.
    let line = s.execute("line", &json!({"points": [[20.0, 0.0], [30.0, 0.0]]})).unwrap();
    let line = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    s.execute("block", &json!({"name": "LAYERREF", "base": [20.0, 0.0], "handles": [line.hex()]})).unwrap();
    s.execute("refedit", &json!({"name": "LAYERREF"})).unwrap();
    let before = s.state().unwrap().doc.clone();
    let e = s.execute("refset", &json!({"add": [leaf.hex()]})).expect_err("refset").to_string();
    assert!(e.to_lowercase().contains("locked"), "{e}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    s.execute("refclose", &json!({"save": false})).unwrap();
}
