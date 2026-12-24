//! XDATA group 1003 names a layer, so it is a reference to that layer: PURGE, LAYER delete and
//! layout.saveas keep the layer (issue #4401), and renaming, merging and deleting layers follow it
//! (issue #4376). Group 1000 text that reads the same is never changed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_engine::doc::{Drawing, RawTag};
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
        assert!(s.execute("layer.delete", &json!({ "name": n })).is_err(), "{n}");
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
    let dir = folder("saveas");
    let mut s = scene();
    let path = dir.0.join("sheet.dxf");
    s.execute("layout.saveas", &json!({ "name": "Layout1", "path": path.to_string_lossy() })).unwrap();
    let back = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
    assert!(values(&back, 1003).contains(&"InLayout".to_string()), "{:?}", values(&back, 1003));
    assert_no_dangling(&back, "layout.saveas");
    assert!(!has_layer(&back, "Unused"));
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
