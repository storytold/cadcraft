//! XDATA group 1003 names a layer, so it is a reference to that layer: PURGE, LAYER delete and
//! layout.saveas keep the layer (issue #4401), and renaming, merging and deleting layers follow it
//! (issue #4376). Group 1000 text that reads the same is never changed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_engine::doc::{Block, Drawing, EntityKind, Handle, RawTag, XrefStatus};
use serde_json::{Value, json};

/// What `entmake` and `entmod` need, installed by the app: a test can't count on another one.
fn codec() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
}

/// A folder for one test, removed when the test ends.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(tag: &str) -> Folder {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xdata-layers").join(format!("{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

fn tag(code: i32, value: &str) -> RawTag {
    RawTag { code, value: value.into() }
}

fn line(s: &mut Session) -> String {
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

/// Give the object the XDATA of an application: a layer reference and the same word as text.
fn name_layer(s: &mut Session, handle: &str, layer: &str) {
    s.execute("properties.set", &json!({ "handles": [handle], "xdata": { "DEMOAPP": [[1003, layer], [1000, layer]] } })).unwrap();
}

/// The XDATA values of code `code` on every object of model space, layouts and blocks.
fn values(d: &Drawing, code: i32) -> Vec<String> {
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    let mut out: Vec<String> =
        stores.flat_map(|s| s.iter()).flat_map(|e| e.common.xdata.iter().filter(|t| t.code == code).map(|t| t.value.clone())).collect();
    out.sort();
    out
}

/// No XDATA names a layer the drawing lacks.
fn assert_no_dangling(d: &Drawing, context: &str) {
    for n in values(d, 1003) {
        assert!(d.layer(&n).is_some(), "{context}: XDATA names {n:?}, layers {:?}", d.layers.iter().map(|l| &l.name).collect::<Vec<_>>());
    }
}

/// Lines on layer 0 in model space, a layout and a block, each naming a layer of its own that no
/// object is on.
fn scene() -> Session {
    let mut s = Session::new();
    for n in ["InModel", "InLayout", "InBlock", "Unused"] {
        s.execute("layer.new", &json!({ "name": n })).unwrap();
    }
    let h = line(&mut s);
    name_layer(&mut s, &h, "InModel");
    let h = line(&mut s);
    name_layer(&mut s, &h, "InBlock");
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [h] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let h = line(&mut s);
    name_layer(&mut s, &h, "InLayout");
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s
}

fn has_layer(d: &Drawing, name: &str) -> bool {
    d.layer(name).is_some()
}

#[test]
fn purge_and_layer_delete_keep_a_layer_only_xdata_names() {
    let mut s = scene();
    s.execute("purge", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(!has_layer(d, "Unused"), "PURGE still removes what nothing uses");
    assert_no_dangling(d, "purge");
    for n in ["InModel", "InLayout", "InBlock"] {
        let e = s.execute("layer.delete", &json!({ "name": n })).unwrap_err();
        assert_eq!(e.to_string(), format!("Layer \"{n}\" was not deleted: it is named by xdata."));
    }
    // What the file holds after saving and reading it again still resolves.
    let bytes = cadcraft_io::write(s.doc().unwrap(), "a.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "a.dxf").unwrap();
    assert_eq!(values(&back, 1003).len(), 3);
    assert_no_dangling(&back, "read back");
}

#[test]
fn a_layout_saved_as_a_drawing_keeps_the_layers_its_xdata_names() {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = folder("saveas");
    // A DWG holds a 1003 value as the layer's handle, so without the layer the name is lost.
    for file in ["sheet.dwg", "sheet.dxf"] {
        let mut s = scene();
        let path = dir.0.join(file);
        s.execute("layout.saveas", &json!({ "name": "Layout1", "path": path.to_string_lossy() })).unwrap();
        let back = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
        for code in [1003, 1000] {
            assert!(values(&back, code).contains(&"InLayout".to_string()), "{file} {code}: {:?}", values(&back, code));
        }
        assert_no_dangling(&back, file);
        assert!(has_layer(&back, "InLayout") && !has_layer(&back, "Unused"), "{file}");
    }
}

#[test]
fn renaming_a_layer_renames_its_xdata_references_and_not_the_text() {
    for (cmd, params) in
        [("rename", json!({ "table": "layer", "from": "InBlock", "to": "Moved" })), ("layer.set", json!({ "name": "inblock", "newName": "Moved" }))]
    {
        let mut s = scene();
        // References CADCraft keeps from a file without modelling them: on two table records and an
        // extension object. They are compared without case.
        let kept = || vec![tag(1001, "DEMOAPP"), tag(1003, "INBLOCK"), tag(1000, "INBLOCK")];
        let d = s.doc_mut().unwrap();
        let f = Arc::make_mut(&mut d.foreign);
        f.records.insert(("APPID".into(), "DEMOAPP".into()), ForeignExtra { xdata: kept(), ..ForeignExtra::default() });
        f.records.insert(("LTYPE".into(), "CONTINUOUS".into()), ForeignExtra { xdata: kept(), ..ForeignExtra::default() });
        f.objects.push(ForeignObject { handle: cadcraft_engine::doc::Handle(0xF00), kind: "XRECORD".into(), tags: kept() });
        s.execute(cmd, &params).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(values(d, 1003), ["InLayout", "InModel", "Moved"], "{cmd}");
        assert_eq!(values(d, 1000), ["InBlock", "InLayout", "InModel"], "{cmd}");
        let groups = d.foreign.records.values().map(|x| &x.xdata).chain(d.foreign.objects.iter().map(|o| &o.tags));
        for g in groups {
            let got: Vec<(i32, &str)> = g.iter().map(|t| (t.code, t.value.as_str())).collect();
            assert_eq!(got, [(1001, "DEMOAPP"), (1003, "Moved"), (1000, "INBLOCK")], "{cmd}");
        }
        assert_no_dangling(d, cmd);
    }
}

#[test]
fn only_a_kept_record_naming_a_layer_keeps_it_from_purge() {
    let mut s = Session::new();
    for n in ["ByRecord", "Itself"] {
        s.execute("layer.new", &json!({ "name": n })).unwrap();
    }
    let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let x = |layer: &str| ForeignExtra { xdata: vec![tag(1001, "DEMOAPP"), tag(1003, layer)], ..ForeignExtra::default() };
    f.records.insert(("LTYPE".into(), "CONTINUOUS".into()), x("ByRecord"));
    // A layer whose own record names it is not thereby in use.
    f.records.insert(("LAYER".into(), "ITSELF".into()), x("Itself"));
    s.execute("purge", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(has_layer(d, "ByRecord") && !has_layer(d, "Itself"));
}

/// A file can name a layout's block record anything, and the record is written under that name.
#[test]
fn the_record_of_a_layout_with_its_own_block_name_keeps_its_layers() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "ByLayout" })).unwrap();
    let d = s.doc_mut().unwrap();
    d.layouts.last_mut().unwrap().block_name = Some("Sheet".into());
    let xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "ByLayout")];
    Arc::make_mut(&mut d.foreign).records.insert(("BLOCK_RECORD".into(), "SHEET".into()), ForeignExtra { xdata, ..ForeignExtra::default() });
    s.execute("purge", &json!({})).unwrap();
    assert!(has_layer(s.doc().unwrap(), "ByLayout"));
}

#[test]
fn what_is_kept_for_an_object_that_is_gone_does_not_keep_a_layer() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "OfAttribute" })).unwrap();
    let h = line(&mut s);
    // As a file's attribute leaves it: kept by its block reference's handle (here any object).
    let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "OfAttribute")];
    f.records.insert(("ATTRIB".into(), format!("{h}/TAG/0")), ForeignExtra { xdata, ..ForeignExtra::default() });
    s.execute("purge", &json!({})).unwrap();
    assert!(has_layer(s.doc().unwrap(), "OfAttribute"), "the object is there");
    s.execute("erase", &json!({ "handles": [h] })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    assert!(!has_layer(s.doc().unwrap(), "OfAttribute"), "the object is gone");
}

#[test]
fn a_name_no_layer_can_have_is_refused_and_changes_nothing() {
    codec();
    let mut s = Session::new();
    let h = line(&mut s);
    for name in ["a/b", "Edge "] {
        let r = s.execute("properties.set", &json!({ "handles": [h], "xdata": { "DEMOAPP": [[1003, name]] } }));
        assert!(r.is_err(), "{name:?}");
        let code = format!(r#"(entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "{name}")))))"#);
        s.execute("lisp", &json!({ "code": code })).unwrap();
        let code = format!(r#"(setq e (entget (entlast))) (entmod (append e '((-3 ("DEMOAPP" (1003 . "{name}"))))))"#);
        s.execute("lisp", &json!({ "code": code })).unwrap();
    }
    let d = s.doc().unwrap();
    assert!(values(d, 1003).is_empty(), "{:?}", values(d, 1003));
    assert_eq!(d.model.iter().count(), 1);
}

#[test]
fn an_object_brought_back_after_a_purge_still_names_a_layer_that_exists() {
    let mut s = Session::new();
    let h = line(&mut s);
    name_layer(&mut s, &h, "Linked");
    s.execute("erase", &json!({ "handles": [h] })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    assert!(!has_layer(s.doc().unwrap(), "Linked"));
    s.execute("oops", &json!({})).unwrap();
    assert_eq!(values(s.doc().unwrap(), 1003), ["Linked"], "oops");
    assert_no_dangling(s.doc().unwrap(), "oops");

    s.execute("lisp", &json!({ "code": "(setq e (entlast)) (entdel e)" })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    assert!(!has_layer(s.doc().unwrap(), "Linked"));
    s.execute("lisp", &json!({ "code": "(entdel e)" })).unwrap();
    assert_eq!(values(s.doc().unwrap(), 1003), ["Linked"], "entdel");
    assert_no_dangling(s.doc().unwrap(), "entdel");
}

#[test]
fn merging_and_deleting_layers_follows_the_references() {
    for (cmd, params, target) in [
        ("laymrg", json!({ "from": ["InBlock", "InModel"], "to": "InLayout" }), "InLayout"),
        ("laydel", json!({ "names": ["InBlock", "InModel"] }), "0"),
    ] {
        let mut s = scene();
        s.execute(cmd, &params).unwrap();
        let d = s.doc().unwrap();
        let mut expected = vec![target, "InLayout", target];
        expected.sort();
        assert_eq!(values(d, 1003), expected, "{cmd}");
        assert_eq!(values(d, 1000), ["InBlock", "InLayout", "InModel"], "{cmd}");
        assert_no_dangling(d, cmd);
    }
}

#[test]
fn copied_objects_take_the_layers_their_xdata_names() {
    crate::refedit_xref::hooks();
    let dir = folder("copy");
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Linked" })).unwrap();
    let h = line(&mut s);
    name_layer(&mut s, &h, "Linked");
    let path = dir.0.join("part.dxf");
    s.execute("wblock", &json!({ "path": path.to_string_lossy(), "handles": [h] })).unwrap();
    s.execute("copyclip", &json!({ "handles": [h] })).unwrap();

    let written = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
    assert_eq!(values(&written, 1003), ["Linked"]);
    assert_no_dangling(&written, "wblock");

    s.execute("new", &json!({})).unwrap();
    s.execute("pasteclip", &json!({})).unwrap();
    assert_eq!(values(s.doc().unwrap(), 1003), ["Linked"]);
    assert_no_dangling(s.doc().unwrap(), "paste");

    s.execute("new", &json!({})).unwrap();
    s.execute("insert", &json!({ "file": path.to_string_lossy(), "at": [0, 0] })).unwrap();
    assert_no_dangling(s.doc().unwrap(), "insert");
    assert_eq!(values(s.doc().unwrap(), 1003), ["Linked"]);
}

#[test]
fn writing_a_reference_to_a_missing_layer_makes_the_layer() {
    codec();
    let mut s = Session::new();
    let h = line(&mut s);
    name_layer(&mut s, &h, "BySet");
    assert_no_dangling(s.doc().unwrap(), "properties.set");
    for code in [
        r#"(entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "ByMake")))))"#,
        r#"(setq e (entget (entlast)))
           (entmod (append e '((-3 ("DEMOAPP" (1003 . "ByMod"))))))"#,
        r#"(entmake '((0 . "BLOCK") (2 . "B") (70 . 0) (10 0 0 0)))
           (entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "ByBlock")))))
           (entmake '((0 . "ENDBLK")))"#,
    ] {
        s.execute("lisp", &json!({ "code": code })).unwrap();
        assert_no_dangling(s.doc().unwrap(), code);
    }
    for n in ["BySet", "ByMod", "ByBlock"] {
        assert!(values(s.doc().unwrap(), 1003).contains(&n.to_string()), "{n}: {:?}", values(s.doc().unwrap(), 1003));
    }
}

#[test]
fn an_xref_brought_in_bound_and_detached_keeps_its_references_resolving() {
    crate::refedit_xref::hooks();
    for option in ["bind", "detach"] {
        let dir = folder(option);
        // The referenced drawing: a line naming a layer no object of it is on.
        let mut source = Session::new();
        source.execute("layer.new", &json!({ "name": "Linked" })).unwrap();
        let h = line(&mut source);
        name_layer(&mut source, &h, "Linked");
        std::fs::write(dir.0.join("site.dxf"), cadcraft_io::write(source.doc().unwrap(), "site.dxf").unwrap()).unwrap();
        let host = dir.0.join("host.dxf");
        std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), &host).unwrap()).unwrap();

        let mut s = Session::new();
        s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
        s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap();
        assert_eq!(values(s.doc().unwrap(), 1003), ["site|Linked"], "attached");
        assert_no_dangling(s.doc().unwrap(), "attached");
        // A host object can name an xref's layer too.
        let h = line(&mut s);
        name_layer(&mut s, &h, "site|Linked");
        let _: Value = s.execute("-xref", &json!({ "option": option, "names": "site" })).unwrap();
        assert_no_dangling(s.doc().unwrap(), option);
        let expected: &[&str] = if option == "bind" { &["site$0$Linked", "site$0$Linked"] } else { &["0"] };
        assert_eq!(values(s.doc().unwrap(), 1003), expected, "{option}");
    }
}

/// A file's record of a layout, as the reader keeps it: its XDATA naming `layer`.
fn keep_layout_record(s: &mut Session, block: &str, layer: &str) {
    s.execute("layer.new", &json!({ "name": layer })).unwrap();
    let xdata = vec![tag(1001, "DEMOAPP"), tag(1003, layer)];
    let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    f.records.insert(("BLOCK_RECORD".into(), block.to_ascii_uppercase()), ForeignExtra { xdata, ..ForeignExtra::default() });
}

#[test]
fn the_record_of_a_deleted_layout_keeps_no_layer() {
    let mut s = Session::new();
    s.doc_mut().unwrap().layouts.last_mut().unwrap().block_name = Some("*Paper_Space229".into());
    keep_layout_record(&mut s, "*Paper_Space229", "OfDeleted");
    // The records the writer gives the layouts that stay.
    keep_layout_record(&mut s, "*Paper_Space", "OfFirst");
    s.execute("layout.new", &json!({ "name": "Third", "viewport": false })).unwrap();
    keep_layout_record(&mut s, "*Paper_Space1", "OfThird");
    s.execute("purge", &json!({})).unwrap();
    for n in ["OfDeleted", "OfFirst", "OfThird"] {
        assert!(has_layer(s.doc().unwrap(), n), "{n}: its layout is there");
    }
    s.execute("layout.delete", &json!({ "name": "Layout2" })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    // Third is now written as `*Paper_Space0`, so "OfThird" above is no longer its record either.
    let d = s.doc().unwrap();
    assert!(!has_layer(d, "OfDeleted"), "its layout is gone");
    assert!(has_layer(d, "OfFirst"));
}

#[test]
fn an_object_brought_back_still_has_the_layers_of_the_data_kept_for_it() {
    for (key, restore) in [("ATTRIB", "oops"), ("ATTRIB", "entdel"), ("OBJECT", "oops"), ("OBJECT", "entdel")] {
        let context = format!("{key}, {restore}");
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "OfKept" })).unwrap();
        let h = line(&mut s);
        // What a file's attribute or object leaves: kept by the object's handle (here any object).
        let handle = s.doc().unwrap().model.iter().next().unwrap().handle;
        let kept = ForeignExtra { xdata: vec![tag(1001, "DEMOAPP"), tag(1003, "OfKept")], ..ForeignExtra::default() };
        let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
        if key == "ATTRIB" {
            f.records.insert(("ATTRIB".into(), format!("{h}/TAG/0")), kept);
        } else {
            f.entities.insert(handle, kept);
        }
        if restore == "oops" {
            s.execute("erase", &json!({ "handles": [h] })).unwrap();
        } else {
            s.execute("lisp", &json!({ "code": "(setq e (entlast)) (entdel e)" })).unwrap();
        }
        s.execute("purge", &json!({})).unwrap();
        assert!(!has_layer(s.doc().unwrap(), "OfKept"), "{context}: the object is gone");
        if restore == "oops" {
            s.execute("oops", &json!({})).unwrap();
        } else {
            s.execute("lisp", &json!({ "code": "(entdel e)" })).unwrap();
        }
        assert_eq!(s.doc().unwrap().model.iter().count(), 1, "{context}");
        assert!(has_layer(s.doc().unwrap(), "OfKept"), "{context}");
    }
}

#[test]
fn an_object_that_cannot_come_back_makes_no_layer() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout2" })).unwrap();
    let h = line(&mut s);
    name_layer(&mut s, &h, "Linked");
    s.execute("lisp", &json!({ "code": "(setq e (entlast)) (entdel e)" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.execute("layout.delete", &json!({ "name": "Layout2" })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    assert!(!has_layer(s.doc().unwrap(), "Linked"));
    let result = s.execute("lisp", &json!({ "code": "(entdel e)" })).unwrap();
    assert!(!has_layer(s.doc().unwrap(), "Linked"), "{result}");
}

/// The layer names group 1003 holds anywhere in the drawing written as DXF, tables included.
/// Each must be a layer of the drawing.
fn written_layer_references(d: &Drawing, context: &str) -> Vec<String> {
    let text = String::from_utf8(cadcraft_io::write(d, "a.dxf").unwrap()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let names: Vec<String> = lines.as_chunks::<2>().0.iter().filter(|pair| pair[0].trim() == "1003").map(|pair| pair[1].to_string()).collect();
    for n in &names {
        assert!(has_layer(d, n), "{context}: the file names the missing layer {n:?}");
    }
    names
}

/// A layout "Third" as a file holds one: under `record`, whose XDATA names the layer "OfDeleted".
fn layout_from_a_file(s: &mut Session, record: &str) {
    s.execute("layout.new", &json!({ "name": "Third", "viewport": false })).unwrap();
    s.doc_mut().unwrap().layouts.last_mut().unwrap().block_name = Some(record.into());
    keep_layout_record(s, record, "OfDeleted");
}

#[test]
fn a_new_layout_takes_nothing_from_the_record_of_one_that_is_gone() {
    // Deleted here, or a record the file already had no layout for.
    for (there, make) in [(true, "layout.new"), (true, "layout.copy"), (false, "layout.new"), (false, "layout.copy")] {
        let context = format!("{there}, {make}");
        let mut s = Session::new();
        if there {
            layout_from_a_file(&mut s, "*Paper_Space1");
            assert_eq!(written_layer_references(s.doc().unwrap(), &context), ["OfDeleted"]);
            s.execute("layout.delete", &json!({ "name": "Third" })).unwrap();
        } else {
            keep_layout_record(&mut s, "*Paper_Space1", "OfDeleted");
        }
        s.execute("purge", &json!({})).unwrap();
        assert!(!has_layer(s.doc().unwrap(), "OfDeleted"), "{context}");
        s.execute(make, &json!({ "name": "Fourth", "from": "Layout1", "to": "Fourth" })).unwrap();
        assert!(written_layer_references(s.doc().unwrap(), &context).is_empty(), "{context}");
    }
}

#[test]
fn a_layout_from_a_template_takes_nothing_from_the_record_of_one_that_is_gone() {
    crate::refedit_xref::hooks();
    let dir = folder("template");
    let mut source = Session::new();
    source.execute("layout.new", &json!({ "name": "Fourth", "viewport": false })).unwrap();
    let path = dir.0.join("office.dxf");
    std::fs::write(&path, cadcraft_io::write(source.doc().unwrap(), &path).unwrap()).unwrap();

    let mut s = Session::new();
    keep_layout_record(&mut s, "*Paper_Space1", "OfDeleted");
    s.execute("purge", &json!({})).unwrap();
    assert!(!has_layer(s.doc().unwrap(), "OfDeleted"));
    s.execute("layout.template", &json!({ "path": path.to_string_lossy(), "layouts": "Fourth" })).unwrap();
    assert!(written_layer_references(s.doc().unwrap(), "template").is_empty());
}

#[test]
fn deleting_a_layout_leaves_the_record_of_a_block_of_the_same_name() {
    let mut s = Session::new();
    layout_from_a_file(&mut s, "Sheet");
    // A block renamed to the name of the layout's block record brings its own record there.
    let h = line(&mut s);
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [h] })).unwrap();
    keep_layout_record(&mut s, "B", "OfBlock");
    s.execute("rename", &json!({ "table": "block", "from": "B", "to": "Sheet" })).unwrap();
    s.execute("layout.delete", &json!({ "name": "Third" })).unwrap();
    assert_eq!(written_layer_references(s.doc().unwrap(), "deleted"), ["OfBlock"]);
}

#[test]
fn a_kept_reference_to_the_record_of_a_deleted_layout_names_no_record() {
    let mut s = Session::new();
    layout_from_a_file(&mut s, "*Paper_Space1");
    let reference = cadcraft_engine::doc::Handle(0xFFF0);
    let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    f.targets.insert(reference, ("BLOCK_RECORD".into(), "*PAPER_SPACE1".into()));
    s.execute("layout.delete", &json!({ "name": "Third" })).unwrap();
    s.execute("layout.new", &json!({ "name": "Fourth", "viewport": false })).unwrap();
    assert_eq!(s.doc().unwrap().foreign.targets[&reference].1, "");
}

#[test]
fn deleting_a_layout_without_a_stored_record_name_forgets_the_record_it_is_written_under() {
    let mut s = Session::new();
    assert!(s.doc().unwrap().layouts.iter().all(|l| l.block_name.is_none()));
    keep_layout_record(&mut s, "*Paper_Space", "OfDeleted");
    s.execute("layout.delete", &json!({ "name": "Layout1" })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    assert!(!has_layer(s.doc().unwrap(), "OfDeleted"));
}

#[test]
fn undo_of_deleting_a_layout_brings_back_its_record_and_the_layer() {
    let mut s = Session::new();
    layout_from_a_file(&mut s, "*Paper_Space1");
    s.execute("layout.delete", &json!({ "name": "Third" })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    s.undo().unwrap();
    s.undo().unwrap();
    let d = s.doc().unwrap();
    assert!(d.layout("Third").is_some() && has_layer(d, "OfDeleted"));
    assert_eq!(written_layer_references(d, "undone"), ["OfDeleted"]);
    // A name another layout's file gave it as well is not the deleted one's to take away.
    s.doc_mut().unwrap().layouts[1].block_name = Some("*Paper_Space1".into());
    s.execute("layout.delete", &json!({ "name": "Third" })).unwrap();
    s.execute("purge", &json!({})).unwrap();
    assert!(has_layer(s.doc().unwrap(), "OfDeleted"));
}

#[test]
fn entdel_brings_an_object_back_once_its_layout_is_back() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout2" })).unwrap();
    line(&mut s);
    s.execute("lisp", &json!({ "code": "(setq e (entlast)) (entdel e)" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.execute("layout.delete", &json!({ "name": "Layout2" })).unwrap();
    s.execute("lisp", &json!({ "code": "(entdel e)" })).unwrap();
    while s.doc().unwrap().layout("Layout2").is_none() {
        assert!(s.undo().unwrap().is_some());
    }
    s.execute("lisp", &json!({ "code": "(entdel e)" })).unwrap();
    assert_eq!(s.doc().unwrap().layout("Layout2").map(|l| l.entities.iter().count()), Some(1));
}

#[test]
fn xbind_needs_the_layer_an_object_is_on_but_not_one_only_its_xdata_names() {
    for (layer, xdata, binds) in [("SITE|Walls", None, false), ("0", Some("SITE|Walls"), true)] {
        let mut s = Session::new();
        line(&mut s);
        let d = s.doc_mut().unwrap();
        let mut e = (**d.model.iter().next().unwrap()).clone();
        // LAYERP can take an xref's layer away while the blocks loaded from it stay.
        e.common.layer = layer.into();
        e.common.xdata = xdata.map(|n| vec![tag(1001, "DEMOAPP"), tag(1003, n)]).unwrap_or_default();
        let mut host = Block::new("SITE");
        host.xref_path = Some("site.dxf".into());
        host.xref_status = XrefStatus::Loaded;
        let mut block = Block::new("SITE|B");
        block.entities.push(e);
        d.blocks.insert("SITE".into(), Arc::new(host));
        d.blocks.insert("SITE|B".into(), Arc::new(block));
        let bound = s.execute("xbind", &json!({ "type": "block", "names": "SITE|B" }));
        assert_eq!(bound.is_ok(), binds, "{layer}: {bound:?}");
        assert_eq!(s.doc().unwrap().block("SITE$0$B").is_some(), binds, "{layer}");
    }
}

#[test]
fn endblk_publishes_no_block_whose_xdata_names_a_layer_that_has_gone() {
    codec();
    let mut s = Session::new();
    s.doc_mut().unwrap().ensure_layer("SITE|Walls");
    let begin = r#"(entmake '((0 . "BLOCK") (2 . "BL") (70 . 0) (10 0 0 0)))
        (entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "SITE|Walls")))))"#;
    s.execute("lisp", &json!({ "code": begin })).unwrap();
    // As detaching its xref would take it away.
    s.doc_mut().unwrap().layers.retain(|l| l.name != "SITE|Walls");
    let result = s.execute("lisp", &json!({ "code": r#"(entmake '((0 . "ENDBLK")))"# })).unwrap();
    assert!(s.doc().unwrap().block("BL").is_none(), "{result}");
}

/// The layer names of the drawing that read `étage` in some case of their letters.
fn floors(d: &Drawing) -> Vec<&str> {
    d.layers.iter().map(|l| l.name.as_str()).filter(|n| n.to_lowercase() == "étage").collect()
}

#[test]
fn a_reference_differing_in_case_from_a_layer_is_not_written() {
    codec();
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    let h = line(&mut s);
    let error = s.execute("properties.set", &json!({ "handles": [h], "xdata": { "DEMOAPP": [[1003, "étage"]] } })).unwrap_err().to_string();
    assert!(error.contains("Étage"), "{error}");
    for code in [
        r#"(entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "étage")))))"#,
        r#"(entmod (append (entget (entlast)) '((-3 ("DEMOAPP" (1003 . "étage"))))))"#,
    ] {
        let result = s.execute("lisp", &json!({ "code": code })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!((d.model.iter().count(), values(d, 1003).len()), (1, 0), "{code}: {result}");
    }
    assert_eq!(floors(s.doc().unwrap()), ["Étage"]);
}

#[test]
fn what_comes_back_makes_no_second_spelling_of_a_layer() {
    for (kept, restore) in [(false, "oops"), (false, "entdel"), (true, "oops"), (true, "entdel")] {
        let context = format!("{kept}, {restore}");
        let mut s = Session::new();
        let h = line(&mut s);
        if kept {
            let handle = s.doc().unwrap().model.iter().next().unwrap().handle;
            let extra = ForeignExtra { xdata: vec![tag(1001, "DEMOAPP"), tag(1003, "étage")], ..ForeignExtra::default() };
            Arc::make_mut(&mut s.doc_mut().unwrap().foreign).entities.insert(handle, extra);
        } else {
            name_layer(&mut s, &h, "étage");
        }
        if restore == "oops" {
            s.execute("erase", &json!({ "handles": [h] })).unwrap();
        } else {
            s.execute("lisp", &json!({ "code": "(setq e (entlast)) (entdel e)" })).unwrap();
        }
        s.execute("purge", &json!({})).unwrap();
        s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
        if restore == "oops" {
            s.execute("oops", &json!({})).unwrap();
        } else {
            s.execute("lisp", &json!({ "code": "(entdel e)" })).unwrap();
        }
        let d = s.doc().unwrap();
        assert_eq!(d.model.iter().count(), 1, "{context}");
        assert_eq!(floors(d), ["Étage"], "{context}");
        let named = match kept {
            true => d.foreign.entities.values().flat_map(|x| x.xdata.iter()).filter(|t| t.code == 1003).map(|t| t.value.clone()).collect(),
            false => values(d, 1003),
        };
        assert_eq!(named, ["Étage"], "{context}");
    }
}

#[test]
fn endblk_makes_no_second_spelling_of_a_members_layer() {
    codec();
    let mut s = Session::new();
    let code = r#"(entmake '((0 . "BLOCK") (2 . "BL") (70 . 0) (10 0 0 0)))
        (entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "étage")))))
        (entmake '((0 . "LINE") (8 . "Étage") (10 0 0 0) (11 5 0 0)))
        (entmake '((0 . "ENDBLK")))"#;
    let result = s.execute("lisp", &json!({ "code": code })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.block("BL").is_some(), "{result}");
    assert_eq!(floors(d), ["Étage"], "{result}");
    assert_eq!(values(d, 1003), ["Étage"], "{result}");
}

#[test]
fn endblk_keeps_the_block_when_the_layer_was_made_in_other_letters_meanwhile() {
    codec();
    let mut s = Session::new();
    let begin = r#"(entmake '((0 . "BLOCK") (2 . "BL") (70 . 0) (10 0 0 0)))
        (entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "étage")))))"#;
    s.execute("lisp", &json!({ "code": begin })).unwrap();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    let result = s.execute("lisp", &json!({ "code": r#"(entmake '((0 . "ENDBLK")))"# })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.block("BL").is_some(), "{result}");
    assert_eq!(floors(d), ["Étage"], "{result}");
    assert_eq!(values(d, 1003), ["Étage"], "{result}");
}

#[test]
fn a_paste_brings_no_second_spelling_for_xdata() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "étage" })).unwrap();
    let h = line(&mut s);
    name_layer(&mut s, &h, "étage");
    s.execute("copyclip", &json!({ "handles": [h] })).unwrap();
    s.execute("new", &json!({})).unwrap();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    let source = s.docs[0].doc.clone();
    s.execute("pasteclip", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.model.iter().count(), 1);
    assert_eq!(floors(d), ["Étage"]);
    assert_eq!(values(d, 1003), ["Étage"]);
    // The drawing copied from keeps its spelling.
    assert_eq!(values(&source, 1003), ["étage"]);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().model.iter().count(), 0, "one step takes the paste back, its spelling with it");
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(values(s.doc().unwrap(), 1003), ["Étage"]);
    // So the layer no object is on is kept, and the value follows it.
    s.execute("purge", &json!({})).unwrap();
    assert_eq!(floors(s.doc().unwrap()), ["Étage"]);
    s.execute("layer.set", &json!({ "name": "Étage", "newName": "Floor" })).unwrap();
    assert_eq!(values(s.doc().unwrap(), 1003), ["Floor"]);
}

#[test]
fn the_name_is_taken_in_kept_data_and_by_the_same_value_on_other_objects() {
    let mut s = Session::new();
    // As a file can hold them: a layer of an xref, named with letters of another case.
    s.doc_mut().unwrap().ensure_layer("x|Étage");
    let h = line(&mut s);
    let erased = s.doc().unwrap().model.iter().next().unwrap().handle;
    let extra = ForeignExtra { xdata: vec![tag(1001, "DEMOAPP"), tag(1003, "x|étage")], ..ForeignExtra::default() };
    Arc::make_mut(&mut s.doc_mut().unwrap().foreign).entities.insert(erased, extra);
    line(&mut s);
    let other = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(other, |e| e.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "x|étage")]).unwrap();
    s.execute("erase", &json!({ "handles": [h] })).unwrap();
    s.execute("oops", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(values(d, 1003), ["x|Étage"]);
    let kept: Vec<&str> = d.foreign.entities.values().flat_map(|x| x.xdata.iter()).filter(|t| t.code == 1003).map(|t| t.value.as_str()).collect();
    assert_eq!(kept, ["x|Étage"]);
}

#[test]
fn the_system_clipboard_text_names_the_layer_that_goes_with_it() {
    crate::refedit_xref::hooks();
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    // A second spelling, as merging a file can leave one.
    s.doc_mut().unwrap().ensure_layer("étage");
    let h = line(&mut s);
    s.execute("properties.set", &json!({ "handles": [h], "layer": "Étage" })).unwrap();
    name_layer(&mut s, &h, "étage");
    s.execute("copyclip", &json!({ "handles": [h] })).unwrap();
    let text = cadcraft_engine::cmd::clipboard::system_text(&s).expect("DXF text");
    let back = cadcraft_io::read(text.as_bytes(), Path::new("clipboard.dxf")).unwrap();
    assert!(has_layer(&back, "Étage") && !has_layer(&back, "étage"), "layers {:?}", back.layers.iter().map(|l| &l.name).collect::<Vec<_>>());
    assert_eq!(values(&back, 1003), ["Étage"]);
}

#[test]
fn two_spellings_written_at_once_make_one_layer_and_read_the_same() {
    let mut s = Session::new();
    let h = line(&mut s);
    s.execute("properties.set", &json!({ "handles": [h], "xdata": { "DEMOAPP": [[1003, "étage"], [1003, "ÉTAGE"]] } })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(floors(d), ["étage"]);
    assert_eq!(values(d, 1003), ["étage", "étage"]);
}

#[test]
fn entmod_leaves_a_spelling_the_object_already_carried() {
    codec();
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    line(&mut s);
    let handle = s.doc().unwrap().model.iter().next().unwrap().handle;
    // As a file can hold it.
    s.doc_mut().unwrap().modify_entity(handle, |e| e.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "étage")]).unwrap();
    let result = s.execute("lisp", &json!({ "code": r#"(entmod (entget (entlast) '("DEMOAPP")))"# })).unwrap();
    assert_eq!(values(s.doc().unwrap(), 1003), ["étage"], "{result}");
}

#[test]
fn saving_an_edited_xref_brings_no_second_spelling_for_xdata() {
    crate::refedit_xref::hooks();
    // A host layer only XDATA names stays behind; one an object is on comes as on any save.
    for on_it in [false, true] {
        let dir = folder(if on_it { "respell-used" } else { "respell" });
        let mut source = Session::new();
        source.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
        line(&mut source);
        let site = dir.0.join("site.dxf");
        std::fs::write(&site, cadcraft_io::write(source.doc().unwrap(), &site).unwrap()).unwrap();
        let host = dir.0.join("host.dxf");
        std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), &host).unwrap()).unwrap();

        let mut s = Session::new();
        s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
        let xref = s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap()["handle"].clone();
        s.execute("layer.new", &json!({ "name": "étage" })).unwrap();
        s.execute("refedit", &json!({ "handle": xref })).unwrap();
        let h = line(&mut s);
        name_layer(&mut s, &h, "étage");
        if on_it {
            s.execute("properties.set", &json!({ "handles": [h], "layer": "étage" })).unwrap();
        }
        s.execute("refclose", &json!({ "option": "save" })).unwrap();

        let back = cadcraft_io::read(&std::fs::read(&site).unwrap(), &site).unwrap();
        assert_eq!(values(&back, 1003), [if on_it { "étage" } else { "Étage" }]);
        assert!(has_layer(&back, "Étage"));
        assert_eq!(has_layer(&back, "étage"), on_it, "layers {:?}", back.layers.iter().map(|l| &l.name).collect::<Vec<_>>());
    }
}

#[test]
fn a_value_that_names_a_different_layer_is_never_respelled() {
    let mut s = Session::new();
    for n in ["Étage", "Etage", "Ètage"] {
        s.execute("layer.new", &json!({ "name": n })).unwrap();
    }
    line(&mut s);
    let other = s.doc().unwrap().model.iter().next().unwrap().handle;
    // Names that differ in more than case: another accent, none, one spelled with a combining
    // accent, one letter more. As a file can hold them.
    let held = ["etage", "ètage", "e\u{301}tage", "étages"];
    let xdata: Vec<RawTag> = std::iter::once(tag(1001, "OTHERAPP")).chain(held.iter().map(|n| tag(1003, n))).collect();
    s.doc_mut().unwrap().modify_entity(other, |e| e.common.xdata = xdata.clone()).unwrap();
    let layers: Vec<String> = floors(s.doc().unwrap()).iter().map(|n| n.to_string()).collect();
    // OOPS brings `étage` back, which takes the name `Étage`.
    let h = line(&mut s);
    let brought = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(brought, |e| e.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "étage")]).unwrap();
    s.execute("erase", &json!({ "handles": [h] })).unwrap();
    s.execute("oops", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.entity(other).unwrap().common.xdata, xdata);
    assert_eq!(floors(d), layers);
    let mut expected: Vec<&str> = held.iter().copied().chain(["Étage"]).collect();
    expected.sort_unstable();
    assert_eq!(values(d, 1003), expected);
}

#[test]
fn an_empty_cancelled_or_refused_route_changes_no_value_and_no_undo() {
    crate::refedit_xref::hooks();
    let dir = folder("no-op");
    let mut source = Session::new();
    source.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    line(&mut source);
    let site = dir.0.join("site.dxf");
    std::fs::write(&site, cadcraft_io::write(source.doc().unwrap(), &site).unwrap()).unwrap();
    let host = dir.0.join("host.dxf");
    std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), &host).unwrap()).unwrap();

    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    let xref = s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap()["handle"].clone();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    line(&mut s);
    let kept = s.doc().unwrap().model.iter().last().unwrap().handle;
    // As a file can hold it: a route that brought `étage` in would respell it.
    let xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "étage")];
    s.doc_mut().unwrap().modify_entity(kept, |e| e.common.xdata = xdata.clone()).unwrap();
    let state = |s: &Session| (s.doc().unwrap().entity(kept).unwrap().common.xdata.clone(), s.state().unwrap().undo.len());

    let before = state(&s);
    assert!(s.execute("pasteclip", &json!({})).is_err(), "the clipboard is empty");
    assert_eq!(state(&s), before);
    s.execute("copyclip", &json!({ "handles": [kept.hex()] })).unwrap();
    s.cmdline("pasteclip").unwrap();
    s.cancel();
    assert!(s.running.is_none());
    assert_eq!(state(&s), before);

    s.execute("refedit", &json!({ "handle": xref })).unwrap();
    line(&mut s);
    let drawn = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(drawn, |e| e.common.xdata = xdata.clone()).unwrap();
    // The file changes under the edit, so REFCLOSE refuses to write it.
    line(&mut source);
    std::fs::write(&site, cadcraft_io::write(source.doc().unwrap(), &site).unwrap()).unwrap();
    let file = std::fs::read(&site).unwrap();
    let before = state(&s);
    let refused = s.execute("refclose", &json!({ "option": "save" }));
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(state(&s), before);
    assert_eq!(std::fs::read(&site).unwrap(), file);
}

/// The drawing has layer `Étage`, and a line whose XDATA spells it `étage`, as a file can hold it.
fn holds_another_spelling(s: &mut Session) -> Handle {
    s.doc_mut().unwrap().ensure_layer("Étage");
    line(s);
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "étage")]).unwrap();
    h
}

fn spelled(s: &Session, h: Handle) -> String {
    s.doc().unwrap().entity(h).unwrap().common.xdata[1].value.clone()
}

/// Define block `name` of one line, naming `layer` in its XDATA unless `layer` is empty.
fn put_block(s: &mut Session, name: &str, layer: &str) {
    line(s);
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    if !layer.is_empty() {
        s.doc_mut().unwrap().ensure_layer(layer);
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, layer)]).unwrap();
    }
    s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": [h.hex()] })).unwrap();
}

/// Add dimension style `S`, its arrowheads drawn with block `arrow`.
fn put_dim_style(s: &mut Session, arrow: &str) {
    let d = s.doc_mut().unwrap();
    let mut style = d.dim_styles.iter().next().unwrap().clone();
    style.name = "S".into();
    style.arrow_block = arrow.into();
    d.dim_styles.push(style);
}

#[test]
fn a_paste_reads_no_names_from_a_block_the_drawing_has() {
    let mut s = Session::new();
    put_block(&mut s, "B", "étage");
    s.execute("insert", &json!({ "name": "B", "at": [0, 0] })).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
    s.execute("new", &json!({})).unwrap();
    put_block(&mut s, "B", "");
    let kept = holds_another_spelling(&mut s);
    s.execute("pasteclip", &json!({})).unwrap();
    assert_eq!(spelled(&s, kept), "étage");
}

#[test]
fn a_paste_reads_no_names_from_the_arrowheads_of_a_dimension_style_the_drawing_has() {
    let mut s = Session::new();
    put_block(&mut s, "Tip", "étage");
    put_dim_style(&mut s, "Tip");
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.style = "S".into();
            }
        })
        .unwrap();
    s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
    s.execute("new", &json!({})).unwrap();
    put_dim_style(&mut s, "");
    let kept = holds_another_spelling(&mut s);
    s.execute("pasteclip", &json!({})).unwrap();
    assert!(s.doc().unwrap().block("Tip").is_none(), "the drawing's own style needs no `Tip`");
    assert_eq!(spelled(&s, kept), "étage");
}

#[test]
fn saving_an_edited_xref_leaves_the_spellings_the_file_had() {
    crate::refedit_xref::hooks();
    let dir = folder("respell-kept");
    let mut source = Session::new();
    holds_another_spelling(&mut source);
    let site = dir.0.join("site.dxf");
    std::fs::write(&site, cadcraft_io::write(source.doc().unwrap(), &site).unwrap()).unwrap();
    let host = dir.0.join("host.dxf");
    std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), &host).unwrap()).unwrap();

    let mut s = Session::new();
    s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
    let xref = s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap()["handle"].clone();
    s.execute("refedit", &json!({ "handle": xref })).unwrap();
    line(&mut s);
    s.execute("refclose", &json!({ "option": "save" })).unwrap();

    let back = cadcraft_io::read(&std::fs::read(&site).unwrap(), &site).unwrap();
    assert_eq!(values(&back, 1003), ["étage"]);
}

#[test]
fn an_application_written_over_in_other_letters_names_no_layer_and_changes_no_other_object() {
    codec();
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    line(&mut s);
    let handle = s.doc().unwrap().model.iter().next().unwrap().handle;
    // As a file can hold it: a spelling of the layer that is not its own.
    s.doc_mut().unwrap().modify_entity(handle, |e| e.common.xdata = vec![tag(1001, "OTHER"), tag(1003, "étage")]).unwrap();
    let h = line(&mut s);
    // The first application is replaced by the second, which removes it: nothing is named.
    let given = json!({ "handles": [h], "xdata": { "APP": [[1003, "étage"], [1003, "Ghost"]], "app": null } });
    s.execute("properties.set", &given).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(values(d, 1003), ["étage"], "the other object is untouched");
    assert!(!has_layer(d, "Ghost"), "no layer for a value the call leaves nowhere");
    assert_eq!(floors(d), ["Étage"]);

    for code in [
        r#"(entmod (append (entget (entlast)) '((-3 ("APP" (1003 . "étage") (1003 . "Ghost")) ("app")))))"#,
        r#"(entmod (append (entget (entlast)) '((-3 ("APP" (1003 . "Ghost")) ("app" (1003 . "Étage"))))))"#,
    ] {
        s.execute("lisp", &json!({ "code": code })).unwrap();
        let d = s.doc().unwrap();
        assert!(!has_layer(d, "Ghost"), "{code}");
        assert_eq!(floors(d), ["Étage"], "{code}");
        assert!(values(d, 1003).iter().all(|n| n == "étage" || n == "Étage"), "{code}: {:?}", values(d, 1003));
    }
    // Written the other way round, the value that stays is the one used.
    s.execute("properties.set", &json!({ "handles": [h], "xdata": { "APP": [[1003, "Ghost"]] } })).unwrap();
    assert!(has_layer(s.doc().unwrap(), "Ghost"));
}

#[test]
fn an_empty_layer_name_is_refused_by_every_write_unless_the_object_carries_it() {
    codec();
    let mut s = Session::new();
    let h = line(&mut s);
    assert!(s.execute("properties.set", &json!({ "handles": [h], "xdata": { "DEMOAPP": [[1003, ""]] } })).is_err());
    s.execute("lisp", &json!({ "code": r#"(entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0) (-3 ("DEMOAPP" (1003 . "")))))"# })).unwrap();
    s.execute("lisp", &json!({ "code": r#"(entmod (append (entget (entlast)) '((-3 ("DEMOAPP" (1003 . ""))))))"# })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.model.iter().count() == 1 && d.model.iter().all(|e| e.common.xdata.is_empty()), "nothing was written");

    // As a file can hold it: the object may keep what it carries.
    let handle = d.model.iter().next().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(handle, |e| e.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "")]).unwrap();
    s.execute("properties.set", &json!({ "handles": [h], "xdata": { "DEMOAPP": [[1003, ""], [1000, "note"]] } })).unwrap();
    assert_eq!(values(s.doc().unwrap(), 1003), [""]);
    assert_eq!(values(s.doc().unwrap(), 1000), ["note"]);
}

#[test]
fn one_call_names_the_same_missing_layers_on_many_objects() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    let hs: Vec<String> = (0..4).map(|_| line(&mut s)).collect();
    let refs: Vec<Value> = ["One", "Two", "étage", "ONE"].iter().map(|n| json!([1003, n])).collect();
    // Refused whole when one name collides with a layer: nothing is made for the others.
    let r = s.execute("properties.set", &json!({ "handles": hs, "xdata": { "DEMOAPP": refs } }));
    assert!(r.is_err());
    assert!(!has_layer(s.doc().unwrap(), "One"));
    let refs: Vec<Value> = ["One", "Two", "Étage", "ONE"].iter().map(|n| json!([1003, n])).collect();
    s.execute("properties.set", &json!({ "handles": hs, "xdata": { "DEMOAPP": refs } })).unwrap();
    let d = s.doc().unwrap();
    let mut layers: Vec<&str> = d.layers.iter().map(|l| l.name.as_str()).filter(|n| !["0", "Defpoints"].contains(n)).collect();
    layers.sort_unstable();
    assert_eq!(layers, ["One", "Two", "Étage"]);
    assert_eq!(values(d, 1003).len(), 16);
    assert_no_dangling(d, "many objects");
}

#[test]
fn an_erased_object_that_spells_an_xrefs_layer_in_another_case_keeps_the_reference() {
    crate::refedit_xref::hooks();
    for restore in ["oops", "entdel"] {
        let dir = folder(&format!("case-{restore}"));
        let mut source = Session::new();
        source.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
        line(&mut source);
        std::fs::write(dir.0.join("site.dxf"), cadcraft_io::write(source.doc().unwrap(), "site.dxf").unwrap()).unwrap();
        let host = dir.0.join("host.dxf");
        std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), &host).unwrap()).unwrap();

        let mut s = Session::new();
        s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
        s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap();
        let h = line(&mut s);
        name_layer(&mut s, &h, "site|Étage");
        let mine = s.doc().unwrap().model.iter().find(|e| e.handle.hex() == h).unwrap().handle;
        // Written as a file might have it: the layer's name with another letter case.
        s.doc_mut()
            .unwrap()
            .modify_entity(mine, |e| e.common.xdata.iter_mut().filter(|t| t.code == 1003).for_each(|t| t.value = "site|étage".into()))
            .unwrap();
        if restore == "oops" {
            s.execute("erase", &json!({ "handles": [h] })).unwrap();
            s.execute("oops", &json!({})).unwrap();
        } else {
            s.execute("lisp", &json!({ "code": "(setq e (entlast)) (entdel e) (entdel e)" })).unwrap();
        }
        let d = s.doc().unwrap();
        assert!(d.entity(mine).is_some(), "{restore}: back");
        assert_eq!(values(d, 1003), ["site|Étage"], "{restore}");
    }
}

#[test]
fn an_erased_object_that_names_a_detached_xrefs_layer_comes_back_on_layer_0() {
    crate::refedit_xref::hooks();
    for restore in ["oops", "entdel"] {
        let dir = folder(restore);
        let mut source = Session::new();
        source.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
        line(&mut source);
        std::fs::write(dir.0.join("site.dxf"), cadcraft_io::write(source.doc().unwrap(), "site.dxf").unwrap()).unwrap();
        let host = dir.0.join("host.dxf");
        std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), &host).unwrap()).unwrap();

        let mut s = Session::new();
        s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
        s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap();
        let h = line(&mut s);
        name_layer(&mut s, &h, "site|Walls");
        let mine = s.doc().unwrap().model.iter().find(|e| e.handle.hex() == h).unwrap().handle;
        let back = |s: &mut Session| {
            if restore == "oops" {
                s.execute("oops", &json!({})).unwrap();
            } else {
                s.execute("lisp", &json!({ "code": "(entdel e)" })).unwrap();
            }
        };
        let erase = |s: &mut Session| {
            if restore == "oops" {
                s.execute("erase", &json!({ "handles": [h] })).unwrap();
            } else {
                s.execute("lisp", &json!({ "code": "(setq e (entlast)) (entdel e)" })).unwrap();
            }
        };
        erase(&mut s);
        s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
        back(&mut s);
        let d = s.doc().unwrap();
        assert!(d.entity(mine).is_some(), "{restore}: back");
        assert_eq!(values(d, 1003), ["0"], "{restore}");
        assert_eq!(values(d, 1000), ["site|Walls"], "{restore}: text is not a reference");
        assert_no_dangling(d, restore);

        // UNDO of the detach brings the layer back; what is erased then keeps naming it.
        let mut s = Session::new();
        s.execute("open", &json!({ "path": host.to_string_lossy() })).unwrap();
        s.execute("xattach", &json!({ "path": "site.dxf", "at": [0, 0] })).unwrap();
        let h2 = line(&mut s);
        name_layer(&mut s, &h2, "site|Walls");
        erase(&mut s);
        s.execute("-xref", &json!({ "option": "detach", "names": "site" })).unwrap();
        s.execute("undo", &json!({})).unwrap();
        back(&mut s);
        let d = s.doc().unwrap();
        assert_eq!(values(d, 1003), ["site|Walls"], "{restore}: after UNDO of the detach");
        assert_no_dangling(d, restore);
    }
}
