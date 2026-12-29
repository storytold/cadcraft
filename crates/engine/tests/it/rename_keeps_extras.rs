//! RENAME keeps what a renamed layer, block or style carries beyond what CADCraft models, as
//! AutoCAD does: other applications' xdata, its extension dictionary and reactors. A renamed
//! dynamic block stays dynamic, and saving writes the kept data on the new name.

use cadcraft_engine::Session;
use cadcraft_engine::blockedit::CURRENT_DRAWING;
use cadcraft_engine::doc::dynblock::dynamic_block;
use cadcraft_engine::doc::foreign::ForeignObject;
use cadcraft_engine::doc::{Drawing, Handle, RawTag};
use serde_json::json;

/// DXF text from lines of `code value` (the value may be empty).
fn dxf(src: &str) -> String {
    let mut out = String::new();
    for line in src.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (code, value) = line.split_once(' ').unwrap_or((line, ""));
        out.push_str(&format!("{code}\n{value}\n"));
    }
    out
}

/// The dynamic DOOR block drawing (its BLOCK_RECORD has an extension dictionary holding the
/// block's evaluation graph), plus a layer WALLS carrying another application's xdata.
fn session() -> Session {
    let layer = "0 TABLE\n2 LAYER\n5 2\n330 0\n100 AcDbSymbolTable\n70 1\n\
        0 LAYER\n5 10\n330 2\n100 AcDbSymbolTableRecord\n100 AcDbLayerTableRecord\n2 Walls\n70 0\n62 3\n6 Continuous\n\
        1001 ACME_TAGS\n1000 W-01\n1070 7\n0 ENDTAB\n";
    let src = include_str!("../../../io/tests/data/dynblock_door.txt").replace("\r\n", "\n").replacen(
        "0 TABLE\n2 BLOCK_RECORD\n",
        &format!("{layer}0 TABLE\n2 BLOCK_RECORD\n"),
        1,
    );
    let d = cadcraft_io::read_dxf(dxf(&src).as_bytes()).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "rename", None);
    s
}

fn layer_xdata(d: &Drawing, name: &str) -> Vec<(i32, String)> {
    xdata(d, "LAYER", name)
}

fn xdata(d: &Drawing, kind: &str, name: &str) -> Vec<(i32, String)> {
    let key = (kind.to_string(), name.to_string());
    d.foreign.records.get(&key).map(|x| x.xdata.iter().map(|t| (t.code, t.value.trim().to_string())).collect()).unwrap_or_default()
}

fn saved_and_read(s: &Session) -> Drawing {
    cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap()
}

fn acme() -> Vec<(i32, String)> {
    vec![(1001, "ACME_TAGS".into()), (1000, "W-01".into()), (1070, "7".into())]
}

#[test]
fn a_renamed_layer_keeps_its_xdata_through_a_save() {
    let mut s = session();
    assert_eq!(layer_xdata(s.doc().unwrap(), "WALLS"), acme());
    s.execute("rename", &json!({ "table": "layer", "from": "Walls", "to": "Partitions" })).unwrap();
    assert_eq!(layer_xdata(s.doc().unwrap(), "PARTITIONS"), acme());
    let d = saved_and_read(&s);
    assert!(d.layer("Partitions").is_some());
    assert_eq!(layer_xdata(&d, "PARTITIONS"), acme());
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(layer_xdata(s.doc().unwrap(), "WALLS"), acme(), "undo puts it back under the old name");
}

/// A drawing with a viewport configuration and a UCS named "Site", each with its own xdata.
fn session_with_site() -> Session {
    let src = "0 SECTION\n2 TABLES\n\
        0 TABLE\n2 VPORT\n5 8\n330 0\n100 AcDbSymbolTable\n70 1\n\
        0 VPORT\n5 21\n330 8\n100 AcDbSymbolTableRecord\n100 AcDbViewportTableRecord\n2 Site\n70 0\n\
        10 0.0\n20 0.0\n11 1.0\n21 1.0\n12 5.0\n22 5.0\n40 10.0\n41 1.0\n\
        1001 ACME_TAGS\n1000 V-02\n0 ENDTAB\n\
        0 TABLE\n2 UCS\n5 7\n330 0\n100 AcDbSymbolTable\n70 1\n\
        0 UCS\n5 20\n330 7\n100 AcDbSymbolTableRecord\n100 AcDbUCSTableRecord\n2 Site\n70 0\n\
        10 1.0\n20 2.0\n30 0.0\n11 0.0\n21 1.0\n31 0.0\n12 -1.0\n22 0.0\n32 0.0\n\
        1001 ACME_TAGS\n1000 W-01\n1070 7\n0 ENDTAB\n0 ENDSEC\n0 EOF\n";
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(dxf(src).as_bytes()).unwrap(), "rename", None);
    s
}

fn vport_xdata() -> Vec<(i32, String)> {
    vec![(1001, "ACME_TAGS".to_string()), (1000, "V-02".to_string())]
}

/// A viewport configuration and a UCS may share a name: renaming the first takes its own data
/// along and leaves the UCS's.
#[test]
fn a_renamed_viewport_configuration_keeps_its_own_xdata_only() {
    let mut s = session_with_site();
    s.execute("rename", &json!({ "table": "vport", "from": "Site", "to": "Plan" })).unwrap();
    let d = saved_and_read(&s);
    assert!(d.vports.iter().any(|v| v.name == "Plan"));
    assert_eq!((xdata(&d, "UCS", "SITE"), xdata(&d, "VPORT", "PLAN")), (acme(), vport_xdata()));
}

/// Saving a block from the Block Editor puts the drawing's own viewport configurations back, so a
/// rename made there must not take the kept data along. Editing the drawing itself keeps the rename.
#[test]
fn a_viewport_configuration_renamed_in_the_block_editor_keeps_its_xdata() {
    for (edited, name) in [("Door", "Site"), (CURRENT_DRAWING, "Plan")] {
        let mut s = session_with_site();
        let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
        s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [line] })).unwrap();
        s.execute("bedit", &json!({ "name": edited })).unwrap();
        s.execute("rename", &json!({ "table": "vport", "from": "Site", "to": "Plan" })).unwrap();
        s.execute("bclose", &json!({ "save": true })).unwrap();
        let d = saved_and_read(&s);
        assert!(d.vports.iter().any(|v| v.name == name), "{edited}");
        assert_eq!(xdata(&d, "VPORT", &name.to_uppercase()), vport_xdata(), "{edited}");
    }
}

#[test]
fn a_renamed_dynamic_block_stays_dynamic_through_a_save() {
    let mut s = session();
    let before = dynamic_block(s.doc().unwrap(), "Door").expect("Door is a dynamic block");
    s.execute("rename", &json!({ "table": "block", "from": "Door", "to": "Gate" })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.block("Gate").is_some() && d.block("Door").is_none());
    assert_eq!(dynamic_block(d, "Gate").map(|m| m.parameters.len()), Some(before.parameters.len()));
    let d = saved_and_read(&s);
    let after = dynamic_block(&d, "Gate").expect("Gate is still a dynamic block after a save");
    assert_eq!(after.parameters.len(), before.parameters.len());
    assert_eq!(after.actions.len(), before.actions.len());
}

#[test]
fn a_rename_that_only_changes_case_keeps_everything() {
    let mut s = session();
    s.execute("rename", &json!({ "table": "layer", "from": "Walls", "to": "WALLS" })).unwrap();
    s.execute("rename", &json!({ "table": "block", "from": "Door", "to": "DOOR" })).unwrap();
    let d = saved_and_read(&s);
    let layers: Vec<&str> = d.layers.iter().map(|l| l.name.as_str()).filter(|n| n.eq_ignore_ascii_case("walls")).collect();
    assert_eq!(layers, ["WALLS"], "the layer is saved under the new spelling");
    let blocks: Vec<(&str, &str)> =
        d.blocks.iter().filter(|(k, _)| k.eq_ignore_ascii_case("door")).map(|(k, b)| (k.as_str(), b.name.as_str())).collect();
    assert_eq!(blocks, [("DOOR", "DOOR")], "the block is saved under the new spelling");
    assert_eq!(layer_xdata(&d, "WALLS"), acme());
    assert!(dynamic_block(&d, "Door").is_some());
}

/// A table read with a content object (a second copy of its cells) is the one it was after its
/// style is renamed, so the object is saved as read, with its formats.
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn a_renamed_table_style_leaves_the_content_of_its_tables() {
    use cadcraft_engine::doc::{Common, EntityKind, Space, Table, TableCell, TableStyle};
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_imperial();
    d.table_styles.push(TableStyle { name: "Parts".into(), ..TableStyle::default() });
    let cell = |text: &str| TableCell { text: text.into(), ..TableCell::default() };
    let table = Table {
        style: "Parts".into(),
        row_heights: vec![0.4],
        col_widths: vec![2.0; 2],
        cells: vec![vec![cell("alpha"), cell("beta")]],
        ..Table::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    let d = cadcraft_io::read(&cadcraft_io::write(&d, "t.dwg").unwrap(), "t.dwg").unwrap();
    let content = |d: &Drawing| d.foreign.objects.iter().any(|o| o.kind == "TABLECONTENT");
    assert!(content(&d));
    let mut s = Session::empty();
    s.open_drawing(d, "rename", None);
    for (from, to) in [("Parts", "Parts2"), ("Parts2", "PARTS2")] {
        s.execute("rename", &json!({ "table": "tablestyle", "from": from, "to": to })).unwrap();
        let back = saved_and_read(&s);
        assert!(content(&back), "{to}");
        assert!(back.model.iter().any(|e| matches!(&e.kind, EntityKind::Table(t) if t.style == to)), "{to}");
    }
}

/// Keep an object of another program that links to each `(dictionary, name, handle)`.
fn keep_links(s: &mut Session, links: &[(&str, &str, u64)]) {
    let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let tag = |code: i32, value: String| RawTag { code, value };
    let mut tags = vec![tag(5, "FFC0".into()), tag(330, "FFC4".into()), tag(100, "AcDbXrecord".into()), tag(280, "1".into())];
    for &(dictionary, name, handle) in links {
        f.targets.insert(Handle(handle), (format!("NOD/{dictionary}"), name.to_uppercase()));
        tags.push(tag(340, Handle(handle).hex()));
    }
    f.targets.insert(Handle(0xFFC4), ("NOD".into(), String::new()));
    f.dictionary.push(("ACME_LINKS".into(), Handle(0xFFC0)));
    f.objects.push(ForeignObject { handle: Handle(0xFFC0), kind: "XRECORD".into(), tags });
}

/// The names the kept object's links lead to; empty for a cleared link.
fn kept_links(d: &Drawing) -> Vec<String> {
    let at = d.foreign.dictionary.iter().find(|(k, _)| k == "ACME_LINKS").map(|(_, h)| *h);
    let kept = d.foreign.objects.iter().find(|o| Some(o.handle) == at).expect("the kept object is saved");
    kept.tags
        .iter()
        .filter(|t| t.code == 340)
        .map(|t| Handle::parse_hex(&t.value).and_then(|h| d.foreign.targets.get(&h)).map(|k| k.1.clone()).unwrap_or_default())
        .collect()
}

/// An object another program keeps in the drawing links to a layout, a group and a multiline
/// style. The links are found by name, so without the new names a save cleared them.
#[test]
fn a_kept_object_still_links_to_a_renamed_layout_group_and_multiline_style() {
    let mut s = Session::new();
    s.new_drawing(false);
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    s.execute("group", &json!({ "name": "Desk", "handles": [line] })).unwrap();
    s.execute("mlstyle", &json!({ "name": "WALL" })).unwrap();
    let layout = s.doc().unwrap().layouts[0].name.clone();
    let links = [("ACAD_LAYOUT", layout.as_str(), 0xFFC1), ("ACAD_GROUP", "Desk", 0xFFC2), ("ACAD_MLINESTYLE", "WALL", 0xFFC3)];
    keep_links(&mut s, &links);

    s.execute("layout.rename", &json!({ "from": layout, "to": "Plan" })).unwrap();
    s.execute("groupedit", &json!({ "name": "Desk", "rename": "Table" })).unwrap();
    s.execute("mlstyle", &json!({ "name": "WALL", "rename": "BRICK" })).unwrap();

    let d = saved_and_read(&s);
    assert_eq!(kept_links(&d), ["PLAN", "TABLE", "BRICK"]);
}

/// The Block Editor's groups are its own and may have the same name as one of the drawing's:
/// renaming one there must leave links to the drawing's group. Editing the drawing itself renames it.
#[test]
fn a_group_renamed_in_the_block_editor_leaves_links_to_the_drawings_group() {
    for (edited, name) in [("Door", "*A1"), (CURRENT_DRAWING, "LEGS")] {
        let mut s = Session::new();
        s.new_drawing(false);
        let line = |s: &mut Session| s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
        let (grouped, in_block) = (line(&mut s), line(&mut s));
        assert_eq!(s.execute("group", &json!({ "handles": [grouped] })).unwrap()["name"], "*A1");
        s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [in_block] })).unwrap();
        keep_links(&mut s, &[("ACAD_GROUP", "*A1", 0xFFC1)]);
        s.execute("bedit", &json!({ "name": edited })).unwrap();
        if edited == "Door" {
            let leg = line(&mut s);
            assert_eq!(s.execute("group", &json!({ "handles": [leg] })).unwrap()["name"], "*A1");
        }
        s.execute("groupedit", &json!({ "name": "*A1", "rename": "Legs" })).unwrap();
        s.execute("bclose", &json!({ "save": true })).unwrap();
        assert_eq!(kept_links(&saved_and_read(&s)), [name], "{edited}");
    }
}
