//! BSAVEAS under another name: the block edited and the new one stand side by side in the drawing,
//! each with objects of its own, and both come back from a file. No two objects of a drawing can
//! share a handle: a DWG keeps one of the two only.

use std::collections::BTreeSet;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Handle};
use cadcraft_io::{SaveOptions, Version};
use serde_json::{Value, json};

/// Block DOOR, base point (10, 10): two lines, the first with an extension dictionary holding a
/// record of another program, and a reference to it.
const DOOR: &str = "0 SECTION|2 BLOCKS\
    |0 BLOCK|5 20|100 AcDbEntity|8 0|100 AcDbBlockBegin|2 DOOR|70 0|10 10.0|20 10.0|30 0.0|3 DOOR|1 \
    |0 LINE|5 30|102 {ACAD_XDICTIONARY|360 50|102 }|100 AcDbEntity|8 0\
    |100 AcDbLine|10 10.0|20 10.0|30 0.0|11 20.0|21 10.0|31 0.0\
    |0 LINE|5 31|100 AcDbEntity|8 0|100 AcDbLine|10 10.0|20 12.0|30 0.0|11 20.0|21 12.0|31 0.0\
    |0 ENDBLK|5 21|100 AcDbEntity|8 0|100 AcDbBlockEnd|0 ENDSEC\
    |0 SECTION|2 ENTITIES\
    |0 INSERT|5 40|100 AcDbEntity|8 0|100 AcDbBlockReference|2 DOOR|10 0.0|20 0.0|30 0.0|0 ENDSEC\
    |0 SECTION|2 OBJECTS\
    |0 DICTIONARY|5 C|330 0|100 AcDbDictionary|281 1\
    |0 DICTIONARY|5 50|330 30|100 AcDbDictionary|280 1|281 1|3 ACME_DATA|360 51\
    |0 XRECORD|5 51|330 50|100 AcDbXrecord|280 1|1 door-data|0 ENDSEC|0 EOF|";

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// The Block Editor open on DOOR.
fn editing_door() -> Session {
    editing(DOOR)
}

fn editing(door: &str) -> Session {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = door.split_terminator('|').map(|l| l.split_once(' ').map_or(format!("{l}\n\n"), |(c, v)| format!("{c}\n{v}\n"))).collect::<String>();
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read(text.as_bytes(), "door.dxf").unwrap(), "door", None);
    run(&mut s, "bedit", json!({ "name": "DOOR" }));
    s
}

fn line(s: &mut Session, y: f64) -> String {
    run(s, "line", json!({ "points": [[0, y], [10, y]] }))["handles"][0].as_str().unwrap().to_string()
}

/// The heights of the lines of `block`, in order.
fn lines(d: &Drawing, block: &str) -> Vec<f64> {
    let b = d.block(block).unwrap_or_else(|| panic!("no block {block}"));
    b.entities.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.y) } else { None }).collect()
}

fn handles(d: &Drawing, block: &str) -> BTreeSet<Handle> {
    d.block(block).unwrap().entities.iter().map(|e| e.handle).collect()
}

/// Every object of the drawing the editor is open in has a handle no other has.
fn assert_own_handles(s: &Session) {
    let d = s.state().unwrap().drawing();
    let all: Vec<Handle> = d.blocks.values().flat_map(|b| b.entities.handles()).chain(d.model.handles()).collect();
    assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), all.len(), "{all:?}");
}

/// The drawing as each file format and version gives it back.
fn files(d: &Drawing) -> Vec<(String, Drawing)> {
    let mut out = Vec::new();
    for version in Version::ALL {
        for name in ["door.dwg", "door.dxf"] {
            let bytes = cadcraft_io::write_with(d, name, &SaveOptions { version: Some(version), binary: false }).unwrap();
            out.push((format!("{name} {version:?}"), cadcraft_io::read(&bytes, name).unwrap()));
        }
    }
    out
}

#[test]
fn export_keeps_the_editor_objects_apart_from_the_definition() {
    check_editor_copy(|s, format| {
        let out = run(s, "export", json!({ "format": format }));
        cadcraft_engine::cmd::file::base64_decode(out["data"].as_str().unwrap()).unwrap()
    });
}

#[test]
fn whole_drawing_wblock_keeps_the_editor_objects_apart_from_the_definition() {
    let dir = crate::temp_dir::TempDir::new("wblock-editor");
    check_editor_copy(|s, format| {
        let path = dir.path_str(&format!("whole.{format}"));
        if format == "dwg" {
            run(s, "wblock", json!({ "path": path, "name": "*" }));
        } else {
            for input in ["-WBLOCK", &path, "", "*"] {
                s.cmdline(input).unwrap();
            }
        }
        std::fs::read(path).unwrap()
    });
}

fn check_editor_copy(write: impl Fn(&mut Session, &str) -> Vec<u8>) {
    crate::refedit_xref::hooks();
    let mut s = editing_door();
    line(&mut s, 5.0);
    let next = s.doc().unwrap().next_handle();
    let original = handles(s.doc().unwrap(), "DOOR");
    for format in ["dwg", "dxf"] {
        let bytes = write(&mut s, format);
        let back = cadcraft_io::read(&bytes, format!("door.{format}")).unwrap();
        let ys: Vec<_> = back.model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.y) } else { None }).collect();
        assert_eq!(ys, [0.0, 2.0, 5.0], "{format}");
        assert_eq!(lines(&back, "DOOR"), [10.0, 12.0], "{format}");
        assert_eq!(handles(&back, "DOOR"), original, "{format}");
        assert!(back.model.iter().all(|e| !original.contains(&e.handle)), "{format}");
        let dictionary = |h| back.foreign.entities[&h].xdict.unwrap();
        assert_ne!(dictionary(back.model.iter().next().unwrap().handle), dictionary(Handle(0x30)), "{format}");
        assert_eq!(s.doc().unwrap().next_handle(), next, "writing {format} took handles from the editor");
    }
}

#[test]
fn both_blocks_come_back_from_dwg_and_dxf() {
    let mut s = editing_door();
    let source = s.doc().unwrap().block("DOOR").unwrap().clone();
    line(&mut s, 5.0);
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    // Another copy of the copy, and a block saved over.
    line(&mut s, 6.0);
    run(&mut s, "bsaveas", json!({ "name": "SHUTTER" }));
    line(&mut s, 7.0);
    run(&mut s, "bsaveas", json!({ "name": "GATE", "replace": true }));
    line(&mut s, 8.0);
    run(&mut s, "bclose", json!({ "save": true }));
    let d = s.doc().unwrap();
    assert_eq!(d.block("DOOR").unwrap(), &source, "the block edited stays as it was");
    let expected = [("DOOR", vec![10.0, 12.0]), ("SHUTTER", vec![10.0, 12.0, 15.0, 16.0]), ("GATE", vec![10.0, 12.0, 15.0, 16.0, 17.0, 18.0])];
    for (file, back) in files(d) {
        for (block, ys) in &expected {
            assert_eq!(&lines(&back, block), ys, "{block} in {file}");
        }
    }
    assert_own_handles(&s);
}

#[test]
fn the_new_block_has_the_kept_data_too() {
    // The first line in a colour book's colour too, and with extended data that names its record.
    let door = DOOR.replacen("|8 0|100 AcDbLine", "|8 0|62 1|420 13382451|430 RAL$RAL 3020|100 AcDbLine", 1);
    let mut s = editing(&door.replacen("|0 LINE|5 31", "|1001 ACME|1005 51|0 LINE|5 31", 1));
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    run(&mut s, "bclose", json!({ "save": false }));
    let d = s.doc().unwrap();
    for name in ["door.dxf", "door.dwg"] {
        let back = cadcraft_io::read(&cadcraft_io::write(d, name).unwrap(), name).unwrap();
        let line = |block: &str| back.block(block).unwrap().entities.iter().next().unwrap();
        let first = |block: &str| line(block).handle;
        let mut records = BTreeSet::new();
        for block in ["DOOR", "GATE"] {
            let kept = &back.foreign.entities[&first(block)];
            assert!(kept.color_book.as_ref().is_some_and(|(_, name)| name == "RAL$RAL 3020"), "{block} in {name}");
            // The dictionary names its line as its owner, and holds a record of its own.
            let tree = back.foreign.tree(kept.xdict.unwrap());
            let object = |h: &Handle| back.foreign.objects.iter().find(|o| o.handle == *h).unwrap();
            let owner = object(&tree[0]).tags.iter().rfind(|t| t.code == 330).map(|t| t.value.clone());
            assert_eq!(owner, Some(first(block).hex()), "{block} in {name}");
            let record = object(&tree[1]);
            assert!(record.tags.iter().any(|t| t.value == "door-data"), "{block} in {name}");
            let named = line(block).common.xdata.iter().find(|t| t.code == 1005).map(|t| t.value.clone());
            assert_eq!(named, Some(record.handle.hex()), "{block} in {name}");
            records.insert(record.handle);
        }
        assert_eq!(records.len(), 2, "{name}");
    }
}

/// An attribute has a handle too, by which extended data can name it.
#[test]
fn a_line_that_names_an_attribute_names_that_of_its_own_block() {
    let tag = "0 SECTION|2 BLOCKS|0 BLOCK|5 70|100 AcDbEntity|8 0|100 AcDbBlockBegin|2 TAG|70 0|10 0.0|20 0.0|30 0.0|3 TAG|1 \
        |0 ENDBLK|5 71|100 AcDbEntity|8 0|100 AcDbBlockEnd";
    let reference = "|1001 ACME|1005 61|0 INSERT|5 60|100 AcDbEntity|8 0|100 AcDbBlockReference|66 1|2 TAG|10 0.0|20 0.0|30 0.0\
        |0 ATTRIB|5 61|330 60|100 AcDbEntity|8 0|100 AcDbText|10 0.0|20 0.0|30 0.0|40 1.0|1 A1|100 AcDbAttribute|2 ROOM|70 0\
        |0 SEQEND|5 62|100 AcDbEntity|8 0|0 ENDBLK|5 21";
    let mut s = editing(&DOOR.replacen("0 SECTION|2 BLOCKS", tag, 1).replacen("|0 ENDBLK|5 21", reference, 1));
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    run(&mut s, "bclose", json!({ "save": false }));
    let file = String::from_utf8(cadcraft_io::write(s.doc().unwrap(), "door.dxf").unwrap()).unwrap();
    let groups: Vec<&str> = file.lines().map(str::trim).collect();
    let (mut kind, mut attributes, mut named) = ("", Vec::new(), Vec::new());
    for group in groups.as_chunks::<2>().0 {
        match (group[0], kind) {
            ("0", _) => kind = group[1],
            ("5", "ATTRIB") => attributes.push(group[1]),
            ("1005", "LINE") => named.push(group[1]),
            _ => {}
        }
    }
    assert_eq!(attributes.iter().collect::<BTreeSet<_>>().len(), 2, "{attributes:?}");
    assert_eq!(named, attributes);
}

#[test]
fn steps_from_before_the_copy_have_its_handles() {
    let mut s = editing_door();
    let drawn = line(&mut s, 5.0);
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    let of_gate = handles(s.state().unwrap().drawing(), "GATE");
    run(&mut s, "bsaveas", json!({ "name": "SHUTTER" }));
    // Back to before the line was drawn: DOOR's two lines, now SHUTTER's.
    s.undo().unwrap();
    run(&mut s, "bsave", json!({}));
    assert_own_handles(&s);
    assert_eq!(lines(s.state().unwrap().drawing(), "SHUTTER"), [10.0, 12.0]);
    // Forward again.
    s.redo().unwrap();
    run(&mut s, "bsave", json!({}));
    assert_own_handles(&s);
    let d = s.state().unwrap().drawing();
    assert_eq!(lines(d, "SHUTTER"), [10.0, 12.0, 15.0]);
    assert_eq!(handles(d, "GATE"), of_gate, "the first copy keeps its own");
    assert!(!d.block("SHUTTER").unwrap().entities.iter().any(|e| e.handle.hex() == drawn));
}

/// A routine has undo steps of its own, which are from before a BSAVEAS in it too.
#[test]
fn a_step_of_a_routine_has_the_kept_data_too() {
    let u = "(progn (command \"_.LINE\" '(0.0 5.0) '(9.0 5.0) \"\") (command \"_.BSAVEAS\" \"GATE\") (command \"_.U\"))";
    for (routine, undo) in [("(command \"_.BSAVEAS\" \"GATE\")", true), (u, false)] {
        let mut s = editing_door();
        s.cmdline(routine).unwrap();
        if undo {
            s.undo().unwrap();
        }
        line(&mut s, 6.0);
        run(&mut s, "bsave", json!({}));
        assert_own_handles(&s);
        let d = s.state().unwrap().drawing();
        assert_eq!(lines(d, "GATE"), [10.0, 12.0, 16.0], "{routine}");
        for block in ["DOOR", "GATE"] {
            let first = d.block(block).unwrap().entities.iter().next().unwrap().handle;
            let kept = d.foreign.entities.get(&first).and_then(|x| x.xdict);
            assert!(kept.is_some_and(|x| d.foreign.tree(x).len() == 2), "{block} after {routine}");
        }
    }
}

#[test]
fn an_object_erased_before_the_copy_comes_back_into_it() {
    let mut s = editing_door();
    line(&mut s, 5.0);
    let first = s.doc().unwrap().model.handles()[0];
    run(&mut s, "erase", json!({ "handles": [first.hex()] }));
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    run(&mut s, "oops", json!({}));
    run(&mut s, "bsave", json!({}));
    assert_own_handles(&s);
    let d = s.state().unwrap().drawing();
    assert_eq!(lines(d, "GATE").len(), 3);
    assert!(!handles(d, "GATE").contains(&first));
}

#[test]
fn a_dimension_of_the_copy_follows_the_copys_line() {
    let mut s = editing_door();
    line(&mut s, 5.0);
    run(&mut s, "dimlinear", json!({ "p1": [0, 5], "p2": [10, 5], "at": [5, 8] }));
    run(&mut s, "bsave", json!({}));
    let linked = |s: &Session, block: &str| -> Vec<Handle> {
        let d = s.state().unwrap().drawing();
        d.block(block)
            .unwrap()
            .entities
            .iter()
            .filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(&d.assoc) } else { None })
            .flatten()
            .map(|a| a.handle)
            .collect()
    };
    let of_door = linked(&s, "DOOR");
    assert!(!of_door.is_empty(), "the dimension is associative");
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    assert_eq!(linked(&s, "DOOR"), of_door);
    let (d, of_gate) = (s.state().unwrap().drawing(), linked(&s, "GATE"));
    assert_eq!(of_gate.len(), of_door.len());
    assert!(of_gate.iter().all(|h| handles(d, "GATE").contains(h)));
    // The next dimension of the chain goes on from the copy's.
    run(&mut s, "dimcontinue", json!({ "points": [[20, 5]] }));
}

#[test]
fn an_edit_in_place_goes_on_in_the_copy() {
    let mut s = editing_door();
    let knob = line(&mut s, 5.0);
    let knob = run(&mut s, "block", json!({ "name": "KNOB", "base": [0, 5], "handles": [knob] }))["insert"].clone();
    run(&mut s, "bsave", json!({}));
    run(&mut s, "refedit", json!({ "handle": knob }));
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    line(&mut s, 6.0);
    run(&mut s, "refclose", json!({ "save": true }));
    run(&mut s, "bclose", json!({ "save": true }));
    assert_own_handles(&s);
    let d = s.doc().unwrap();
    assert_eq!(lines(d, "KNOB").len(), 2);
    assert_eq!((lines(d, "DOOR"), lines(d, "GATE")), (vec![10.0, 12.0], vec![10.0, 12.0]));
}

/// The copy is closed with the edit in place open, and opened again: discarding the edit shows the
/// reference it hid.
#[test]
fn an_edit_in_place_goes_on_when_the_copy_is_opened_again() {
    let mut s = editing_door();
    let knob = line(&mut s, 5.0);
    let knob = run(&mut s, "block", json!({ "name": "KNOB", "base": [0, 5], "handles": [knob] }))["insert"].clone();
    run(&mut s, "bsave", json!({}));
    run(&mut s, "refedit", json!({ "handle": knob }));
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    run(&mut s, "bclose", json!({ "save": true }));
    run(&mut s, "bedit", json!({ "name": "GATE" }));
    run(&mut s, "refclose", json!({ "save": false }));
    run(&mut s, "bclose", json!({ "save": true }));
    assert_own_handles(&s);
    let gate = s.doc().unwrap().block("GATE").unwrap();
    let shown: Vec<bool> = gate.entities.iter().filter(|e| matches!(e.kind, EntityKind::Insert(_))).map(|e| e.common.visible).collect();
    assert_eq!(shown, [true]);
}

/// The edit went on in GATE, so its objects are not DOOR's: saving it there would leave KNOB and the array empty.
#[test]
fn an_edit_in_place_is_not_saved_from_the_other_block() {
    for (start, end) in [("refedit", "refclose"), ("arrayedit", "arrayclose")] {
        let mut s = editing_door();
        let knob = line(&mut s, 5.0);
        let knob = run(&mut s, "block", json!({ "name": "KNOB", "base": [0, 5], "handles": [knob] }))["insert"].clone();
        let spoke = line(&mut s, 6.0);
        let array = run(&mut s, "arrayrect", json!({ "handles": [spoke], "cols": 2, "rows": 1, "colSpacing": 20 }))["handle"].clone();
        let p = if start == "refedit" { json!({ "handle": knob }) } else { json!({ "handle": array, "source": { "item": [0, 0, 0] } }) };
        run(&mut s, start, p);
        run(&mut s, "bsave", json!({}));
        run(&mut s, "bsaveas", json!({ "name": "GATE" }));
        run(&mut s, "bclose", json!({ "save": true }));
        run(&mut s, "bedit", json!({ "name": "DOOR" }));
        assert!(s.execute(end, &json!({ "save": true })).is_err(), "{end}");
        run(&mut s, "bclose", json!({ "save": true }));
        run(&mut s, "bedit", json!({ "name": "GATE" }));
        let r = run(&mut s, end, json!({ "save": true }));
        assert_eq!(r["saved"], true, "{end}");
        assert_eq!(lines(s.doc().unwrap(), "KNOB").len(), 1, "{end}");
    }
}

/// An edit in place of the drawing's own objects is not the edited block's to save.
#[test]
fn an_edit_in_place_of_the_drawing_is_saved_after_the_block_editor() {
    let mut s = editing_door();
    run(&mut s, "bclose", json!({ "save": true }));
    let knob = line(&mut s, 5.0);
    let knob = run(&mut s, "block", json!({ "name": "KNOB", "base": [0, 5], "handles": [knob] }))["insert"].clone();
    run(&mut s, "refedit", json!({ "handle": knob }));
    run(&mut s, "bedit", json!({ "name": "DOOR" }));
    let refused = s.execute("refclose", &json!({ "save": true })).unwrap_err().to_string();
    assert!(refused.contains("BCLOSE") && !refused.contains("\""), "{refused}");
    run(&mut s, "bclose", json!({ "save": true }));
    run(&mut s, "refclose", json!({ "save": true }));
    assert_eq!(lines(s.doc().unwrap(), "KNOB").len(), 1);
}

/// The copy the edit went on in is purged, and the edit's objects with it: a save must not take them for erased.
#[test]
fn an_edit_in_place_whose_objects_are_gone_does_not_empty_the_block() {
    let mut s = editing_door();
    let knob = line(&mut s, 5.0);
    let knob = run(&mut s, "block", json!({ "name": "KNOB", "base": [0, 5], "handles": [knob] }))["insert"].clone();
    run(&mut s, "refedit", json!({ "handle": knob }));
    run(&mut s, "bsave", json!({}));
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    run(&mut s, "bclose", json!({ "save": true }));
    run(&mut s, "purge", json!({ "what": "blocks", "names": ["GATE"] }));
    run(&mut s, "bedit", json!({ "name": "DOOR" }));
    assert!(s.execute("refclose", &json!({ "save": true })).is_err());
    assert_eq!(lines(s.doc().unwrap(), "KNOB").len(), 1);
    run(&mut s, "refclose", json!({ "save": false }));
    run(&mut s, "bclose", json!({ "save": true }));
    assert_eq!(lines(s.doc().unwrap(), "KNOB").len(), 1);
}

#[test]
fn an_edit_of_an_arrays_source_goes_on_in_the_copy() {
    let mut s = editing_door();
    let knob = line(&mut s, 5.0);
    let array = run(&mut s, "arrayrect", json!({ "handles": [knob], "cols": 2, "rows": 1, "colSpacing": 20 }))["handle"].clone();
    run(&mut s, "bsave", json!({}));
    run(&mut s, "arrayedit", json!({ "handle": array, "source": { "item": [0, 0, 0] } }));
    line(&mut s, 6.0);
    run(&mut s, "bsave", json!({}));
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    line(&mut s, 7.0);
    run(&mut s, "arrayclose", json!({}));
    run(&mut s, "bclose", json!({ "save": true }));
    assert_own_handles(&s);
    // The three lines drawn are the array's; the door's two stay its own.
    let d = s.doc().unwrap();
    assert_eq!(lines(d, "GATE"), [10.0, 12.0]);
    let source = |block: &str| {
        let array = d.block(block).unwrap().entities.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { d.block(&i.block) } else { None });
        array.unwrap().array.as_ref().unwrap().source.clone()
    };
    assert_eq!(lines(d, &source("GATE")).len(), 3);
}

/// Objects from before the edit of an array's source are not part of it, also when they were erased
/// and come back.
#[test]
fn an_object_from_before_the_edit_of_a_source_stays_out_of_it() {
    for (names, erased) in [(&["GATE"][..], true), (&["GATE", "SHUTTER"], true), (&["GATE", "SHUTTER"], false)] {
        let mut s = editing_door();
        let of_door: Vec<String> = handles(s.doc().unwrap(), "DOOR").iter().map(|h| h.hex()).collect();
        let knob = line(&mut s, 5.0);
        let array = run(&mut s, "arrayrect", json!({ "handles": [knob], "cols": 2, "rows": 1, "colSpacing": 20 }))["handle"].clone();
        if erased {
            run(&mut s, "erase", json!({ "handles": of_door }));
        }
        run(&mut s, "arrayedit", json!({ "handle": array, "source": { "item": [0, 0, 0] } }));
        for name in names {
            run(&mut s, "bsaveas", json!({ "name": name }));
        }
        if erased {
            run(&mut s, "oops", json!({}));
        }
        run(&mut s, "arrayclose", json!({}));
        run(&mut s, "bclose", json!({ "save": true }));
        assert_own_handles(&s);
        assert_eq!(lines(s.doc().unwrap(), names[names.len() - 1]), [10.0, 12.0], "{names:?}, erased: {erased}");
    }
}

#[test]
fn saving_the_edited_block_under_another_spelling_is_no_copy() {
    let mut s = editing_door();
    let of_door = handles(s.state().unwrap().drawing(), "DOOR");
    run(&mut s, "rename", json!({ "table": "block", "from": "DOOR", "to": "Door" }));
    run(&mut s, "bclose", json!({ "save": true }));
    assert_eq!(handles(s.doc().unwrap(), "DOOR"), of_door);
}

#[test]
fn copied_uncached_field_respects_edits_to_the_loaded_text() {
    let door = DOOR.replace("|0 ENDBLK", "|0 TEXT|5 60|102 {ACAD_XDICTIONARY|360 70|102 }|100 AcDbEntity|8 0|100 AcDbText|10 0.0|20 0.0|30 0.0|40 1.0|1 MODEL|100 AcDbText|0 ENDBLK")
        .replace("|0 ENDSEC|0 EOF|", "|0 DICTIONARY|5 70|330 60|100 AcDbDictionary|3 ACAD_FIELD|360 71\
        |0 DICTIONARY|5 71|330 70|100 AcDbDictionary|3 TEXT|360 72\
        |0 FIELD|5 72|330 71|1 AcVar|2 %<\\AcVar ctab>%|0 ENDSEC|0 EOF|");
    let mut s = editing(&door);
    run(&mut s, "bsaveas", json!({"name":"GATE"}));
    run(&mut s, "bclose", json!({"save":false}));
    let d = s.doc().unwrap();
    for name in ["DOOR", "GATE"] {
        let text = d.block(name).unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::Text(_))).unwrap();
        let field = d.foreign.text_field(text.handle).unwrap();
        assert_eq!(field.text_for("MODEL", "SHEET").as_deref(), Some("SHEET"));
        assert_eq!(field.text_for("HELLO", "SHEET"), None);
    }
}
