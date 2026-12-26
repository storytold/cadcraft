//! `INSERT name=file` keeps the field of an attribute definition: the definition's extension
//! dictionary and the objects in it come along under new handles, so the attributes the block's
//! references get can carry the field when the drawing is saved.
//!
//! The IO hooks are set once for the whole test binary, so these read real DXF files.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_engine::doc::{Attrib, Common, Drawing, EntityKind, Handle, RawTag, Space, Text};
use cadcraft_engine::geom::Vec3;
use serde_json::json;

use crate::temp_dir::TempDir;

fn tag(code: i32, value: &str) -> RawTag {
    RawTag { code, value: value.into() }
}

/// A DXF file: model space holds a definition NUMBER whose extension dictionary owns the
/// ACAD_FIELD dictionary, which owns a field with a child field; an unrelated XRECORD is not part
/// of that tree. `plain` gives the same definition without any of it, `uncached` a CTAB field that
/// cached no text. Returns the file's text and the five objects' handles in that drawing.
fn file(content: &str) -> (String, Vec<Handle>) {
    let mut d = Drawing::new_imperial();
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.0,
        value: "TEMPLATE".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    let def = Attrib {
        tag: "NUMBER".into(),
        text,
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let def = d.add(&Space::Model, Common::default(), EntityKind::AttDef(def)).unwrap();
    if content == "plain" {
        return (cadcraft_io::write_dxf(&d), Vec::new());
    }
    // Far from the handles the drawing inserted into gives out.
    let h: Vec<Handle> = (0x6000..0x6005).map(Handle).collect();
    let (root, fields, field, child, other) = (h[0], h[1], h[2], h[3], h[4]);
    let object = |handle: Handle, kind: &str, owner: String, mut tags: Vec<RawTag>| {
        tags.splice(0..0, [tag(5, &handle.hex()), tag(330, &owner)]);
        ForeignObject { handle, kind: kind.into(), tags }
    };
    let mut field_tags = vec![tag(1, "_text"), tag(360, &child.hex())];
    if content == "uncached" {
        field_tags.push(tag(2, "%<\\AcVar ctab>%"));
    }
    let f = Arc::make_mut(&mut d.foreign);
    f.entities.insert(def, ForeignExtra { xdict: Some(root), ..Default::default() });
    f.objects.push(object(root, "DICTIONARY", def.hex(), vec![tag(3, "ACAD_FIELD"), tag(360, &fields.hex())]));
    f.objects.push(object(fields, "DICTIONARY", root.hex(), vec![tag(3, "TEXT"), tag(360, &field.hex())]));
    f.objects.push(object(field, "FIELD", fields.hex(), field_tags));
    f.objects.push(object(child, "FIELD", field.hex(), vec![tag(1, "AcVar")]));
    f.objects.push(object(other, "XRECORD", "0".into(), Vec::new()));
    f.classes.push(vec![tag(1, "FIELD"), tag(2, "AcDbField")]);
    (cadcraft_io::write_dxf(&d), h)
}

fn hooks() {
    set_io(IoHooks {
        read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
}

#[test]
fn the_definition_of_an_inserted_file_keeps_its_field() {
    hooks();
    let dir = TempDir::new("insert-file-field");
    let (content, source) = file("field");
    let path = dir.file("border.dxf", content);
    let mut s = Session::new();
    s.execute("insert", &json!({ "name": "BORDER", "file": path, "at": [0, 0], "attribs": { "NUMBER": "A-1" } })).unwrap();
    let d = s.doc().unwrap();
    let def = d.block("BORDER").and_then(|b| b.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_)))).expect("the definition");
    let root = d.foreign.entities.get(&def.handle).and_then(|x| x.xdict).expect("the definition has an extension dictionary");
    let tree = d.foreign.tree(root);
    assert_eq!(tree.len(), 4, "the dictionaries and both fields, not the unrelated object");
    assert!(tree.iter().all(|h| !source.contains(h) && d.foreign.objects.iter().any(|o| o.handle == *h)), "the copies have new handles");
    // The root's owner is the definition, the others point at each other.
    let owner =
        |h: Handle| d.foreign.objects.iter().find(|o| o.handle == h).and_then(|o| o.tags.iter().find(|t| t.code == 330)).map(|t| t.value.clone());
    assert_eq!(owner(tree[0]), Some(def.handle.hex()));
    assert_eq!(owner(tree[1]), Some(tree[0].hex()));
    assert_eq!(owner(tree[3]), Some(tree[2].hex()));
    assert!(d.foreign.classes.iter().any(|c| c.iter().any(|t| t.code == 1 && t.value == "FIELD")), "the field class comes along");
}

#[test]
fn a_definition_without_a_field_gets_none() {
    hooks();
    let dir = TempDir::new("insert-file-nofield");
    let path = dir.file("plain.dxf", file("plain").0);
    let mut s = Session::new();
    s.execute("insert", &json!({ "name": "PLAIN", "file": path, "at": [0, 0] })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.block("PLAIN").is_some());
    assert!(d.foreign.is_empty(), "nothing is kept for a drawing without fields");
}

/// What the field of the definition inserted from a file holding `content` reads as on a tab
/// named SHEET, when the definition's text is `value`.
fn imported_field(content: &str, value: &str) -> Option<String> {
    hooks();
    let dir = TempDir::new(&format!("insert-file-{content}"));
    let path = dir.file("border.dxf", file(content).0);
    let mut s = Session::new();
    s.execute("insert", &json!({ "name": "BORDER", "file": path, "at": [0, 0] })).unwrap();
    let d = s.doc().unwrap();
    let def = d.block("BORDER").and_then(|b| b.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_)))).expect("the definition");
    d.foreign.text_field(def.handle).expect("the definition's field").text_for(value, "SHEET")
}

#[test]
fn an_edit_to_an_imported_uncached_definition_shows() {
    assert_eq!(imported_field("uncached", "TEMPLATE").as_deref(), Some("SHEET"), "unedited, it names the tab");
    assert_eq!(imported_field("uncached", "HELLO"), None, "the edit shows");
}
