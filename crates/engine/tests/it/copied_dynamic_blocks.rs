//! A copy of a dynamic block reference is one too (#4163): it shows the same dynamic block with
//! the same values, and changes on its own. COPY and the other copying commands, grip copies and
//! LAYOUT Copy make it in the drawing; the clipboard and IMPORT bring it, with the dynamic block,
//! to another one. The drawing is the synthetic DOOR block of `dynamic_grips.rs`.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::clipboard;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::dynblock::{made_from, representation};
use cadcraft_engine::doc::foreign::{Foreign, ForeignObject};
use cadcraft_engine::doc::{EntityKind, Handle, RawTag};
use serde_json::{Value, json};

use crate::dynamic_grips;
use crate::temp_dir::TempDir;

/// A drawing with a reference to Door at (100, 0) whose Width is 30: a state of its own, so it
/// shows a generated block and only its kept data says it is a Door.
fn door() -> (Session, Handle) {
    door_with(|src| src)
}

/// [`door`], with the drawing's text changed by `edit` first.
fn door_with(edit: impl Fn(String) -> String) -> (Session, Handle) {
    cadcraft_io::dwg_worker::allow_in_process();
    set_io(IoHooks {
        read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
        write: |drawing, name| cadcraft_io::write(drawing, name).map_err(|e| e.to_string()),
        plot: None,
    });
    let (mut s, h) = dynamic_grips::session_with(edit);
    set(&mut s, h, "Width", "30");
    assert!(block_of(&s, h).starts_with('*'));
    (s, h)
}

fn block_of(s: &Session, h: Handle) -> String {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Insert(i) => i.block.clone(),
        k => panic!("not a block reference: {k:?}"),
    }
}

fn reference(s: &mut Session, h: Handle) -> Value {
    s.execute("blocks.reference", &json!({ "handle": h.hex() })).unwrap()
}

fn set(s: &mut Session, h: Handle, name: &str, value: &str) {
    s.execute("blocks.reference.set", &json!({ "handle": h.hex(), "name": name, "value": value })).unwrap();
}

fn property(s: &mut Session, h: Handle, name: &str) -> Value {
    let r = reference(s, h);
    r["properties"].as_array().and_then(|ps| ps.iter().find(|p| p["name"] == name)).map_or(Value::Null, |p| p["value"].clone())
}

/// Every block reference of model space, in drawing order.
fn references(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Insert(_))).map(|e| e.handle).collect()
}

/// The representation of copy `h` is owned by its own extension dictionary, not the original's.
fn assert_owned(s: &Session, h: Handle, how: &str) {
    let f = &s.doc().unwrap().foreign;
    let object = |h: Handle| f.objects.iter().find(|o| o.handle == h).unwrap();
    let xdict = f.entities[&h].xdict.unwrap();
    let entry = object(xdict).tags.iter().find(|t| matches!(t.code, 350 | 360)).unwrap();
    let root = object(Handle::parse_hex(&entry.value).unwrap());
    assert!(root.tags.iter().any(|t| t.code == 330 && t.value == xdict.hex()), "{how}: {:?}", root.tags);
}

/// Save `s` and open the file again.
fn reopened(s: &mut Session, name: &str) -> Session {
    let dir = TempDir::new("copied_dynamic_blocks");
    let path = dir.file(name, "");
    s.execute("saveas", &json!({ "path": path })).unwrap();
    let mut r = Session::empty();
    r.open_drawing(cadcraft_io::read(&std::fs::read(&path).unwrap(), name).unwrap(), name, None);
    r
}

#[test]
fn every_copying_command_keeps_the_copy_dynamic() {
    let by_handles = |id: &str, mut p: Value| {
        let id = id.to_string();
        move |s: &mut Session, h: Handle| {
            p["handles"] = json!([h.hex()]);
            s.execute(&id, &p).unwrap();
        }
    };
    let mut commands: Vec<(&str, Box<dyn FnMut(&mut Session, Handle)>)> = vec![
        ("copy", Box::new(by_handles("copy", json!({ "delta": [0, 200], "count": 2 })))),
        ("mirror", Box::new(by_handles("mirror", json!({ "p1": [0, 0], "p2": [0, 1] })))),
        ("rotate", Box::new(by_handles("rotate", json!({ "base": [0, 0], "angle": 90, "copy": true })))),
        ("scale", Box::new(by_handles("scale", json!({ "base": [0, 0], "factor": 2, "copy": true })))),
        ("array", Box::new(by_handles("-array", json!({ "rows": 2, "cols": 2, "rowSpacing": 200, "colSpacing": 200 })))),
        (
            "grip copy",
            Box::new(|s, h| {
                s.execute("grip.stretch", &json!({ "grips": [[h.hex(), 0]], "to": [100, 300], "copy": true })).unwrap();
            }),
        ),
        (
            "paste",
            Box::new(|s, h| {
                s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
                s.execute("pasteclip", &json!({ "at": [0, 400] })).unwrap();
            }),
        ),
    ];
    for (name, run) in &mut commands {
        let (mut s, h) = door();
        let original = reference(&mut s, h);
        run(&mut s, h);
        let copies: Vec<Handle> = references(&s).into_iter().filter(|c| *c != h).collect();
        assert!(!copies.is_empty(), "{name}: made no copy");
        for c in copies {
            let copy = reference(&mut s, c);
            assert_eq!((&copy["definition"], &copy["values"]), (&original["definition"], &original["values"]), "{name}");
            assert_owned(&s, c, name);
        }
    }
}

#[test]
fn a_copy_and_its_original_change_apart_and_are_saved() {
    let (mut s, h) = door();
    s.execute("copy", &json!({ "handles": [h.hex()], "delta": [0, 200], "count": 2 })).unwrap();
    let copies: Vec<Handle> = references(&s).into_iter().filter(|c| *c != h).collect();
    let (c, other) = (copies[0], copies[1]);
    set(&mut s, c, "Visibility1", "Closed");
    assert_eq!(property(&mut s, other, "Visibility1"), json!("Open"), "two copies one command made are not one");
    s.execute("erase", &json!({ "handles": [other.hex()] })).unwrap();
    assert_eq!((property(&mut s, c, "Visibility1"), property(&mut s, h, "Visibility1")), (json!("Closed"), json!("Open")));
    set(&mut s, h, "Width", "36");
    assert_eq!(property(&mut s, c, "Width"), json!("30.0000"));
    for name in ["copies.dxf", "copies.dwg"] {
        let mut r = reopened(&mut s, name);
        let got: Vec<_> = references(&r).into_iter().map(|h| (property(&mut r, h, "Width"), property(&mut r, h, "Visibility1"))).collect();
        assert_eq!(got, [(json!("36.0000"), json!("Open")), (json!("30.0000"), json!("Closed"))], "{name}");
    }
}

/// BLOCK and an associative array move the reference into a block, and EXPLODE brings it back out:
/// one from the block, one for each item of the array (after ARRAYEDIT's Source edits it)
#[test]
fn a_reference_put_in_a_block_and_exploded_out_of_it_stays_dynamic() {
    let into: [(&str, Value, usize); 2] = [
        ("block", json!({ "name": "Wall", "base": [0, 0], "keep": "convert" }), 1),
        ("arrayrect", json!({ "rows": 1, "cols": 3, "rowSpacing": 200, "colSpacing": 200, "associative": true }), 3),
    ];
    for (id, mut p, items) in into {
        let (mut s, h) = door();
        p["handles"] = json!([h.hex()]);
        s.execute(id, &p).unwrap();
        let outer = references(&s);
        assert_eq!(outer.len(), 1, "{id}");
        if items > 1 {
            // Editing the array's source takes the reference out of its block and puts it back.
            s.execute("arrayedit", &json!({ "handle": outer[0].hex(), "source": {} })).unwrap();
            s.execute("arrayclose", &json!({ "save": true })).unwrap();
        }
        s.execute("explode", &json!({ "handles": [outer[0].hex()] })).unwrap();
        let out = references(&s);
        assert_eq!(out.len(), items, "{id}");
        for h in &out {
            assert_eq!(property(&mut s, *h, "Width"), json!("30.0000"), "{id}");
            assert_owned(&s, *h, id);
        }
        set(&mut s, out[0], "Width", "36");
        for h in &out[1..] {
            assert_eq!(property(&mut s, *h, "Width"), json!("30.0000"), "{id}: an item changed with another");
        }
    }
}

#[test]
fn a_copied_layout_keeps_its_references_dynamic() {
    let (mut s, h) = door();
    s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("pasteclip", &json!({ "at": [1, 1] })).unwrap();
    s.execute("layout.copy", &json!({ "from": "Layout1", "to": "Sheet" })).unwrap();
    let copy = s.doc().unwrap().layout("Sheet").unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    assert_eq!(property(&mut s, copy, "Width"), json!("30.0000"));
}

/// The one block reference of `s` is a Door 30 wide that can still change, now and once saved,
/// and the generated block it shows names the dynamic block (as AutoCAD finds it).
fn assert_door(mut s: Session, how: &str) {
    let h = references(&s)[0];
    assert_eq!((&reference(&mut s, h)["definition"], property(&mut s, h, "Width")), (&json!("Door"), json!("30.0000")), "{how}");
    let d = s.doc().unwrap();
    let record = &d.foreign.records[&("BLOCK_RECORD".to_string(), block_of(&s, h).to_ascii_uppercase())];
    let named = made_from(record).and_then(|r| d.foreign.targets.get(&r)).cloned();
    assert_eq!(named, Some(("BLOCK_RECORD".to_string(), "DOOR".to_string())), "{how}");
    let mut r = reopened(&mut s, "pasted.dwg");
    let h = references(&r)[0];
    assert_eq!(property(&mut r, h, "Width"), json!("30.0000"), "{how}, reopened");
    let before = r.doc().unwrap().block(&block_of(&r, h)).unwrap().clone();
    set(&mut r, h, "Width", "36");
    assert_eq!(property(&mut r, h, "Width"), json!("36.0000"), "{how}, changed");
    // The change reaches the geometry: the actions still name the block's own objects.
    let after = r.doc().unwrap().block(&block_of(&r, h)).unwrap().clone();
    let kinds = |b: &cadcraft_engine::doc::Block| b.entities.iter().map(|e| e.kind.clone()).collect::<Vec<_>>();
    assert_ne!(kinds(&before), kinds(&after), "{how}: the Width stretch moved nothing");
}

#[test]
fn another_drawing_gets_the_dynamic_block_with_the_reference() {
    let (mut s, h) = door();
    s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
    s.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other", None);
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    assert_door(s, "pasted");

    // The same through the system clipboard, into another window.
    let (mut s, h) = door();
    s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
    let text = clipboard::system_text(&s).unwrap();
    let mut other = Session::new();
    assert!(clipboard::load_system_text(&mut other, &text));
    other.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    assert_door(other, "pasted from the system clipboard");

    let (mut s, _) = door();
    let dir = TempDir::new("imported_dynamic_blocks");
    let path = dir.file("doors.dxf", "");
    s.execute("saveas", &json!({ "path": path })).unwrap();
    let mut other = Session::new();
    other.execute("import", &json!({ "path": path })).unwrap();
    assert_door(other, "imported");
}

#[test]
fn a_block_made_by_a_paste_keeps_the_reference_in_it_dynamic() {
    let (mut s, h) = door();
    s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
    s.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other", None);
    s.execute("pasteblock", &json!({ "at": [0, 0] })).unwrap();
    let made = references(&s)[0];
    s.execute("explode", &json!({ "handles": [made.hex()] })).unwrap();
    let inner = references(&s)[0];
    assert_eq!(property(&mut s, inner, "Width"), json!("30.0000"));
}

/// The target drawing's own plain Door wins, as for any block: a reference to it is no dynamic
/// block's, and the pasted one shows what it showed.
#[test]
fn a_plain_block_of_the_same_name_leaves_the_pasted_reference_as_it_looks() {
    let (mut s, h) = door();
    s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
    s.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other", None);
    let l = s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap()["handles"][0].clone();
    s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [l], "keep": "delete" })).unwrap();
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    let pasted = *references(&s).last().unwrap();
    assert!(block_of(&s, pasted).starts_with('*'));
    assert_eq!(reference(&mut s, pasted), Value::Null);
    assert!(s.doc().unwrap().foreign.entities.get(&pasted).is_none_or(|x| x.xdict.is_none()));
}

/// A drawing that has a Door of its own keeps it. The pasted reference is one of its states when
/// that Door has the same parameters; when it has others, the values would mean something else, so
/// the reference shows what it showed.
#[test]
fn a_pasted_reference_joins_a_dynamic_block_here_only_with_the_same_parameters() {
    // A reference that keeps no visibility state is in the first one, so that one has to be the same.
    let open = "303 Open\n94 2\n332 31\n332 32\n95 2\n333 63\n333 68\n";
    let (closed, ajar) = ("303 Closed\n94 0\n95 0\n", "303 Ajar\n94 0\n95 0\n");
    let two = format!("92 2\n{open}{closed}");
    let three = |a: &str, b: &str, c: &str| format!("92 3\n{a}{b}{c}");
    let copied = three(open, closed, ajar);
    let cases = [
        ("Width", &two, "Width", "Width".to_string(), true),
        ("Span", &two, "Width", "Span".to_string(), false),
        ("the later states in another order", &copied, two.as_str(), three(open, ajar, closed), true),
        ("another state first", &copied, two.as_str(), three(closed, open, ajar), false),
        ("one state fewer", &copied, two.as_str(), two.clone(), false),
    ];
    for (name, here, from, to, joins) in cases {
        let edited = |src: String, from: &str, to: &str| {
            assert!(src.contains(from), "{name}");
            src.replace(from, to)
        };
        let (mut s, h) = door_with(|src| edited(src, &two, here));
        s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
        let (other, _) = dynamic_grips::session_with(|src| edited(src, from, &to));
        s.open_drawing(other.doc().unwrap().clone(), "other", None);
        s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
        let pasted = *references(&s).last().unwrap();
        assert!(block_of(&s, pasted).starts_with('*'), "{name}");
        assert_eq!(property(&mut s, pasted, "Width"), if joins { json!("30.0000") } else { Value::Null }, "{name}");
        assert_eq!(reference(&mut s, pasted).is_null(), !joins, "{name}");
    }
}

/// `n` more objects in the representation of each of `references`, the same ones in all.
fn add_to_representations(s: &mut Session, references: &[Handle], n: usize) {
    let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let first = f.objects.iter().map(|o| o.handle.0).max().unwrap() + 1000;
    let many: Vec<Handle> = (first..first + n as u64).map(Handle).collect();
    f.objects.extend(many.iter().map(|h| ForeignObject { handle: *h, kind: "XRECORD".into(), tags: Vec::new() }));
    for h in references {
        let index = f.object_index();
        let root = representation(f, |h| index.get(&h).copied(), *h).unwrap().root;
        drop(index);
        let tags = &mut f.objects.iter_mut().find(|o| o.handle == root).unwrap().tags;
        for h in &many {
            tags.extend([RawTag { code: 3, value: h.hex() }, RawTag { code: 360, value: h.hex() }]);
        }
    }
}

/// Which of the references pasted into a new drawing are dynamic.
fn pasted_elsewhere(s: &mut Session, handles: &[Handle]) -> Vec<bool> {
    s.execute("copyclip", &json!({ "handles": handles.iter().map(|h| h.hex()).collect::<Vec<_>>() })).unwrap();
    s.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other", None);
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    references(s).into_iter().map(|h| !reference(s, h).is_null()).collect()
}

/// Two references whose representations have an object in common (an unusual file) don't both stay
/// dynamic in another drawing: a change to one would write to the other.
#[test]
fn pasted_references_share_no_object() {
    let (mut s, h) = door();
    s.execute("copy", &json!({ "handles": [h.hex()], "delta": [0, 200] })).unwrap();
    let both = references(&s);
    add_to_representations(&mut s, &both, 1);
    let dynamic = pasted_elsewhere(&mut s, &both);
    assert_eq!((dynamic.len(), dynamic.iter().filter(|d| **d).count()), (2, 1), "{dynamic:?}");
}

/// A representation with more objects than a copy takes is not copied in part: the copy would share
/// the rest with its original and change it, or miss it in another drawing.
#[test]
fn a_representation_too_large_to_copy_leaves_the_copy_plain() {
    let (mut s, h) = door();
    add_to_representations(&mut s, &[h], Foreign::MAX_TREE);
    s.execute("copy", &json!({ "handles": [h.hex()], "delta": [0, 200] })).unwrap();
    let copy = references(&s).into_iter().find(|c| *c != h).unwrap();
    assert_eq!((reference(&mut s, copy), property(&mut s, h, "Width")), (Value::Null, json!("30.0000")));
    assert_eq!(pasted_elsewhere(&mut s, &[h]), [false]);
}

/// Two arrays whose source blocks hold the same reference (ARRAYEDIT's base point gives one of them
/// a source block of its own): pasted together, the items of both stay dynamic, each on its own.
#[test]
fn two_arrays_of_one_reference_pasted_together_stay_dynamic() {
    let (mut s, h) = door();
    let grid = json!({ "handles": [h.hex()], "rows": 1, "cols": 3, "rowSpacing": 200, "colSpacing": 200, "associative": true });
    s.execute("arrayrect", &grid).unwrap();
    let array = references(&s)[0];
    s.execute("copy", &json!({ "handles": [array.hex()], "delta": [0, 500] })).unwrap();
    let arrays = references(&s);
    s.execute("arrayedit", &json!({ "handle": arrays[1].hex(), "base": [110, 500] })).unwrap();
    let arrays: Vec<String> = references(&s).into_iter().map(Handle::hex).collect();
    s.execute("copyclip", &json!({ "handles": arrays })).unwrap();
    s.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other", None);
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    for array in references(&s) {
        s.execute("explode", &json!({ "handles": [array.hex()] })).unwrap();
    }
    let doors = references(&s);
    assert_eq!(doors.len(), 6);
    set(&mut s, doors[0], "Width", "36");
    let widths: Vec<_> = doors.iter().map(|h| property(&mut s, *h, "Width")).collect();
    assert_eq!(widths, ["36.0000", "30.0000", "30.0000", "30.0000", "30.0000", "30.0000"].map(|w| json!(w)));
}

/// ARRAYEDIT's base point gives a copied array blocks of its own: saved, the objects in them are not
/// the ones of the array it was copied from, so the items of both are still dynamic in the file, a
/// replaced item too.
#[test]
fn an_array_and_its_copy_with_another_base_point_stay_dynamic_once_saved() {
    let (mut s, h) = door();
    s.execute("copy", &json!({ "handles": [h.hex()], "delta": [0, 1000] })).unwrap();
    let other = references(&s).into_iter().find(|c| *c != h).unwrap();
    set(&mut s, other, "Width", "36");
    let grid = json!({ "handles": [h.hex()], "rows": 1, "cols": 3, "rowSpacing": 200, "colSpacing": 200, "associative": true });
    s.execute("arrayrect", &grid).unwrap();
    let array = references(&s).into_iter().find(|c| *c != other).unwrap();
    let item = json!({ "handles": [other.hex()], "base": [100, 1000], "items": [[1, 0, 0]] });
    s.execute("arrayedit", &json!({ "handle": array.hex(), "replace": item })).unwrap();
    s.execute("erase", &json!({ "handles": [other.hex()] })).unwrap();
    s.execute("copy", &json!({ "handles": [array.hex()], "delta": [0, 500] })).unwrap();
    let copy = *references(&s).last().unwrap();
    s.execute("arrayedit", &json!({ "handle": copy.hex(), "base": [110, 500] })).unwrap();
    for name in ["arrays.dxf", "arrays.dwg"] {
        let mut r = reopened(&mut s, name);
        for array in references(&r) {
            r.execute("explode", &json!({ "handles": [array.hex()] })).unwrap();
        }
        // A replaced item comes out as a reference to the block its replacement is in.
        for h in references(&r) {
            if reference(&mut r, h).is_null() {
                r.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
            }
        }
        let mut widths: Vec<String> = references(&r).into_iter().map(|h| property(&mut r, h, "Width").to_string()).collect();
        widths.sort();
        assert_eq!(widths, [r#""30.0000""#, r#""30.0000""#, r#""30.0000""#, r#""30.0000""#, r#""36.0000""#, r#""36.0000""#], "{name}");
    }
}
