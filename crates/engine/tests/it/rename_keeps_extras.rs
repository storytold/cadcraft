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

/// Both delete entry points retire the old data, including after a rename. A newly
/// saved configuration of the same name must not inherit it.
#[test]
fn a_deleted_viewport_configuration_does_not_give_its_data_to_a_new_one() {
    for (cmd, params, rename) in
        [("-vports", json!({ "option": "delete", "names": "si*" }), false), ("vports.named", json!({ "name": "plan", "delete": true }), true)]
    {
        let mut s = session_with_site();
        // The old file handle's role may be used by a kept object.
        let old_handle = Handle(0x21);
        std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign).targets.insert(old_handle, ("VPORT".into(), "SITE".into()));
        let name = if rename {
            s.execute("rename", &json!({ "table": "vport", "from": "Site", "to": "Plan" })).unwrap();
            "Plan"
        } else {
            "Site"
        };
        assert_eq!(xdata(s.doc().unwrap(), "VPORT", &name.to_ascii_uppercase()), vport_xdata());
        s.execute(cmd, &params).unwrap();
        assert!(!s.doc().unwrap().vports.iter().any(|v| v.name.eq_ignore_ascii_case(name)));
        assert_eq!(s.doc().unwrap().foreign.targets.get(&old_handle), Some(&("VPORT".into(), String::new())));
        s.execute("undo", &json!({})).unwrap();
        assert_eq!(xdata(s.doc().unwrap(), "VPORT", &name.to_ascii_uppercase()), vport_xdata(), "Undo restores the data");
        assert_eq!(s.doc().unwrap().foreign.targets.get(&old_handle), Some(&("VPORT".into(), name.to_ascii_uppercase())));
        s.execute(cmd, &params).unwrap();
        s.execute("-vports", &json!({ "option": "save", "name": name })).unwrap();
        let d = saved_and_read(&s);
        assert!(d.vports.iter().any(|v| v.name == name));
        assert!(xdata(&d, "VPORT", &name.to_ascii_uppercase()).is_empty());
        assert_eq!(xdata(&d, "UCS", "SITE"), acme(), "the other record keeps its data");
    }
}

/// If the drawing contains case variants of a configuration name, deleting one keeps
/// the shared data and references until the last configuration with that name is gone.
#[test]
fn deleting_one_case_variant_keeps_the_shared_viewport_data() {
    let mut s = session_with_site();
    let d = s.doc_mut().unwrap();
    let mut other = d.vports.iter().find(|v| v.name == "Site").unwrap().clone();
    other.name = "SITE".into();
    d.vports.push(other);
    let old_handle = Handle(0x21);
    std::sync::Arc::make_mut(&mut d.foreign).targets.insert(old_handle, ("VPORT".into(), "SITE".into()));

    assert_eq!(s.execute("vports.named", &json!({ "name": "Site", "delete": true })).unwrap()["deleted"], "Site");
    let d = s.doc().unwrap();
    assert!(!d.vports.iter().any(|v| v.name == "Site"));
    assert!(d.vports.iter().any(|v| v.name == "SITE"));
    assert_eq!(xdata(d, "VPORT", "SITE"), vport_xdata());
    assert_eq!(d.foreign.targets.get(&old_handle), Some(&("VPORT".into(), "SITE".into())));
    assert_eq!(xdata(&saved_and_read(&s), "VPORT", "SITE"), vport_xdata());

    s.execute("vports.named", &json!({ "name": "SITE", "delete": true })).unwrap();
    let d = s.doc().unwrap();
    assert!(!d.vports.iter().any(|v| v.name.eq_ignore_ascii_case("Site")));
    assert!(xdata(d, "VPORT", "SITE").is_empty());
    assert_eq!(d.foreign.targets.get(&old_handle), Some(&("VPORT".into(), String::new())));
}

/// Saving the edited block restores the host's configuration and its kept data.
#[test]
fn deleting_a_viewport_configuration_in_the_block_editor_leaves_the_hosts_data() {
    for (cmd, params) in [("-vports", json!({ "option": "delete", "names": "Site" })), ("vports.named", json!({ "name": "Site", "delete": true }))] {
        let mut s = session_with_site();
        let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
        s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [line] })).unwrap();
        s.execute("bedit", &json!({ "name": "Door" })).unwrap();
        s.execute(cmd, &params).unwrap();
        s.execute("bclose", &json!({ "save": true })).unwrap();
        let d = saved_and_read(&s);
        assert!(d.vports.iter().any(|v| v.name == "Site"));
        assert_eq!(xdata(&d, "VPORT", "SITE"), vport_xdata());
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

/// A DXF with two blocks whose names differ only in case, `TAG` listed first. `Tag`'s record
/// carries another application's xdata and an extension dictionary with a note; `first_block` and
/// `second_block` are put on the BLOCKs of `TAG` and `Tag`.
fn two_spellings_dxf(first_block: &str, second_block: &str) -> String {
    let record = |handle: &str, name: &str, groups: &str, xdata: &str| {
        format!("0 BLOCK_RECORD\n5 {handle}\n{groups}330 1\n100 AcDbSymbolTableRecord\n100 AcDbBlockTableRecord\n2 {name}\n340 0\n{xdata}")
    };
    let block = |handle: &str, end: &str, owner: &str, name: &str, xdata: &str| {
        format!(
            "0 BLOCK\n5 {handle}\n330 {owner}\n100 AcDbEntity\n8 0\n100 AcDbBlockBegin\n2 {name}\n70 0\n10 0\n20 0\n30 0\n3 {name}\n1\n{xdata}\
             0 ENDBLK\n5 {end}\n330 {owner}\n100 AcDbEntity\n8 0\n100 AcDbBlockEnd\n"
        )
    };
    format!(
        "0 SECTION\n2 HEADER\n9 $ACADVER\n1 AC1032\n9 $HANDSEED\n5 100\n0 ENDSEC\n\
         0 SECTION\n2 TABLES\n0 TABLE\n2 BLOCK_RECORD\n5 1\n330 0\n100 AcDbSymbolTable\n70 2\n{}{}0 ENDTAB\n0 ENDSEC\n\
         0 SECTION\n2 BLOCKS\n{}{}0 ENDSEC\n\
         0 SECTION\n2 OBJECTS\n\
         0 DICTIONARY\n5 D\n330 0\n100 AcDbDictionary\n281 1\n\
         0 DICTIONARY\n5 C0\n330 B0\n100 AcDbDictionary\n280 1\n281 1\n3 ACME_NOTE\n360 C1\n\
         0 XRECORD\n5 C1\n330 C0\n100 AcDbXrecord\n280 1\n1 W-01 note\n340 A0\n340 B0\n\
         0 ENDSEC\n0 EOF\n",
        record("A0", "TAG", "", ""),
        record("B0", "Tag", "102 {ACAD_XDICTIONARY\n360 C0\n102 }\n", "1001 ACME_TAGS\n1000 W-01\n1070 7\n"),
        block("A1", "A2", "A0", "TAG", first_block),
        block("B1", "B2", "B0", "Tag", second_block),
    )
}

fn open_two_spellings(src: &str) -> Session {
    let d = cadcraft_io::read_dxf(dxf(src).as_bytes()).unwrap();
    assert!(d.block("Tag").is_some_and(|b| b.name == "Tag") && d.block("TAG").is_some_and(|b| b.name == "TAG"));
    let mut s = Session::empty();
    s.open_drawing(d, "rename", None);
    s
}

/// [`two_spellings_dxf`], opened.
fn two_spellings(first_block: &str, second_block: &str) -> Session {
    open_two_spellings(&two_spellings_dxf(first_block, second_block))
}

/// The block records of `s`'s drawing as saved that carry the xdata or an extension dictionary,
/// as (name, has the xdata, has a dictionary).
fn saved_records(s: &Session) -> Vec<(String, bool, bool)> {
    let text = cadcraft_io::write_dxf(s.doc().unwrap());
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut records: Vec<Vec<(&str, &str)>> = Vec::new();
    for group in lines.as_chunks::<2>().0 {
        if group[0] == "0" {
            records.push(Vec::new());
        }
        if let Some(record) = records.last_mut() {
            record.push((group[0], group[1]));
        }
    }
    records
        .iter()
        .filter(|r| r.first() == Some(&("0", "BLOCK_RECORD")))
        .filter_map(|r| {
            let name = r.iter().find(|g| g.0 == "2")?.1.to_string();
            let xdata = r.contains(&("1001", "ACME_TAGS"));
            let dictionary = r.contains(&("102", "{ACAD_XDICTIONARY"));
            (xdata || dictionary).then_some((name, xdata, dictionary))
        })
        .collect()
}

/// The names, as written, of the BLOCKs of `s`'s drawing as saved that carry `ACME_BEGIN` xdata.
fn saved_blocks(s: &Session) -> Vec<String> {
    let text = cadcraft_io::write_dxf(s.doc().unwrap());
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let (mut found, mut name) = (Vec::new(), None);
    for group in lines.as_chunks::<2>().0 {
        match (group[0], group[1]) {
            ("0", kind) => name = (kind == "BLOCK").then(String::new),
            ("2", value) => name = name.map(|_| value.to_string()),
            ("1001", "ACME_BEGIN") => found.extend(name.clone()),
            _ => {}
        }
    }
    found
}

/// The names of the block records the saved note's two references name.
fn referenced(s: &Session) -> Vec<String> {
    named_blocks(s, ("1", "W-01 note"), "340")
}

/// The names of the block records that the groups `code` of the first saved record with the group
/// `with` name.
fn named_blocks(s: &Session, with: (&str, &str), code: &str) -> Vec<String> {
    let text = cadcraft_io::write_dxf(s.doc().unwrap());
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut records: Vec<Vec<(&str, &str)>> = Vec::new();
    for group in lines.as_chunks::<2>().0 {
        if group[0] == "0" {
            records.push(Vec::new());
        }
        if let Some(record) = records.last_mut() {
            record.push((group[0], group[1]));
        }
    }
    let value = |r: &[(&str, &str)], code: &str| r.iter().find(|g| g.0 == code).map(|g| g.1.to_string());
    let block_records = records.iter().filter(|r| r.first() == Some(&("0", "BLOCK_RECORD")));
    let names: std::collections::HashMap<String, String> = block_records.filter_map(|r| Some((value(r, "5")?, value(r, "2")?))).collect();
    let record = records.iter().find(|r| r.contains(&with)).unwrap();
    record.iter().filter(|g| g.0 == code).map(|g| names.get(g.1).cloned().unwrap_or_default()).collect()
}

/// The note in the extension dictionary kept for the block named `name` (any case), and the
/// xdata kept with it.
fn note_and_xdata(d: &Drawing, name: &str) -> (Option<String>, Vec<(i32, String)>) {
    let key = ("BLOCK_RECORD".to_string(), name.to_ascii_uppercase());
    let Some(extra) = d.foreign.records.get(&key) else { return (None, Vec::new()) };
    let object = |h: cadcraft_engine::doc::Handle| d.foreign.objects.iter().find(|o| o.handle == h);
    let entry =
        |code: i32, o: &cadcraft_engine::doc::foreign::ForeignObject| o.tags.iter().find(|t| t.code == code).map(|t| t.value.trim().to_string());
    let note = extra
        .xdict
        .and_then(object)
        .and_then(|dictionary| entry(360, dictionary))
        .and_then(|h| cadcraft_engine::doc::Handle::parse_hex(&h))
        .and_then(object)
        .and_then(|xrecord| entry(1, xrecord));
    (note, extra.xdata.iter().map(|t| (t.code, t.value.trim().to_string())).collect())
}

fn kept() -> (Option<String>, Vec<(i32, String)>) {
    (Some("W-01 note".into()), acme())
}

#[test]
fn a_renamed_block_takes_its_retained_records_from_a_block_that_differs_only_in_case() {
    let mut s = two_spellings("", "");
    assert_eq!(note_and_xdata(s.doc().unwrap(), "Tag"), kept());
    s.execute("rename", &json!({ "table": "block", "from": "Tag", "to": "Gate" })).unwrap();
    assert_eq!(note_and_xdata(s.doc().unwrap(), "Gate"), kept());
    assert_eq!(saved_records(&s), [("Gate".to_string(), true, true)]);
    let d = saved_and_read(&s);
    assert_eq!(note_and_xdata(&d, "Gate"), kept());
    assert_eq!(note_and_xdata(&d, "TAG"), (None, Vec::new()));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(saved_records(&s), [("Tag".to_string(), true, true)], "undo gives them back to Tag");
}

#[test]
fn a_block_renamed_to_its_own_name_keeps_its_retained_records_to_itself() {
    let mut s = two_spellings("", "");
    s.execute("rename", &json!({ "table": "block", "from": "Tag", "to": "Tag" })).unwrap();
    assert_eq!(saved_records(&s), [("Tag".to_string(), true, true)]);
}

#[test]
fn renaming_the_other_spelling_leaves_the_retained_records() {
    let mut s = two_spellings("", "");
    s.execute("rename", &json!({ "table": "block", "from": "TAG", "to": "Plain" })).unwrap();
    assert_eq!(saved_records(&s), [("Tag".to_string(), true, true)]);
    let d = saved_and_read(&s);
    assert_eq!(note_and_xdata(&d, "Tag"), kept());
    assert_eq!(note_and_xdata(&d, "Plain"), (None, Vec::new()));
}

#[test]
fn a_save_writes_retained_records_on_the_spelling_they_came_with() {
    let s = two_spellings("", "");
    assert_eq!(saved_records(&s), [("Tag".to_string(), true, true)]);
    // Reopened, the records still go with `Tag`, although `TAG` comes first in the file.
    let d = saved_and_read(&s);
    let mut s = Session::empty();
    s.open_drawing(d, "rename", None);
    s.execute("rename", &json!({ "table": "block", "from": "Tag", "to": "Gate" })).unwrap();
    assert_eq!(saved_records(&s), [("Gate".to_string(), true, true)]);
    assert_eq!(note_and_xdata(&saved_and_read(&s), "Gate"), kept());
}

/// The xdata values kept for the BLOCK of the block named `name` (any case).
fn block_xdata(d: &Drawing, name: &str) -> Option<Vec<String>> {
    let key = ("BLOCK".to_string(), name.to_ascii_uppercase());
    d.foreign.records.get(&key).map(|x| x.xdata.iter().map(|t| t.value.trim().to_string()).collect())
}

#[test]
fn each_block_record_and_block_keeps_its_own_spellings_data() {
    let mut s = two_spellings("1001 ACME_BEGIN\n1000 first\n", "");
    assert_eq!(saved_blocks(&s), ["TAG"]);
    let first = Some(vec!["ACME_BEGIN".to_string(), "first".to_string()]);
    s.execute("rename", &json!({ "table": "block", "from": "Tag", "to": "Gate" })).unwrap();
    let d = saved_and_read(&s);
    assert_eq!(note_and_xdata(&d, "Gate"), kept());
    assert_eq!(block_xdata(&d, "TAG"), first, "what came with TAG stays with TAG");
    assert_eq!(saved_blocks(&s), ["TAG"]);
    assert_eq!(block_xdata(&d, "Gate"), None);
}

#[test]
fn data_that_both_spellings_came_with_stays_under_the_shared_name() {
    let mut s = two_spellings("1001 ACME_BEGIN\n1000 first\n", "1001 ACME_BEGIN\n1000 second\n");
    s.execute("rename", &json!({ "table": "block", "from": "Tag", "to": "Gate" })).unwrap();
    let d = saved_and_read(&s);
    assert_eq!(note_and_xdata(&d, "Gate"), kept(), "only Tag came with the record's data");
    assert_eq!(block_xdata(&d, "TAG"), Some(vec!["ACME_BEGIN".to_string(), "first".to_string()]));
    assert_eq!(block_xdata(&d, "Gate"), None);
}

#[test]
fn a_kept_reference_to_either_block_stays_on_it() {
    let mut s = two_spellings("", "");
    assert_eq!(referenced(&s), ["TAG", "Tag"]);
    s.execute("rename", &json!({ "table": "block", "from": "Tag", "to": "Gate" })).unwrap();
    assert_eq!(referenced(&s), ["TAG", "Gate"]);
    let d = saved_and_read(&s);
    let mut reopened = Session::empty();
    reopened.open_drawing(d, "rename", None);
    assert_eq!(referenced(&reopened), ["TAG", "Gate"]);

    let mut s = two_spellings("", "");
    s.execute("rename", &json!({ "table": "block", "from": "TAG", "to": "Plain" })).unwrap();
    assert_eq!(referenced(&s), ["Plain", "Tag"]);
}

#[test]
fn a_link_to_either_block_stays_on_it_through_wblock() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("wblock-spellings");
    let mut s = two_spellings("", "");
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].clone();
    let link = |code: i32, value: &str| RawTag { code, value: value.into() };
    let handle = Handle::parse_hex(line.as_str().unwrap()).unwrap();
    s.doc_mut().unwrap().modify_entity(handle, |e| e.common.xdata = vec![link(1001, "ACME_TAGS"), link(1005, "A0"), link(1005, "B0")]).unwrap();
    let mut objects = vec![line];
    for name in ["TAG", "Tag"] {
        objects.push(s.execute("insert", &json!({ "name": name, "at": [0, 0] })).unwrap()["handle"].clone());
    }
    let path = dir.path_str("part.dxf");
    s.execute("wblock", &json!({ "path": path, "handles": objects })).unwrap();
    let part = cadcraft_io::read_dxf(&std::fs::read(path).unwrap()).unwrap();
    let xdata = part.model.iter().flat_map(|e| &e.common.xdata);
    let linked: Vec<&str> =
        xdata.filter(|t| t.code == 1005).map(|t| part.foreign.target_spellings[&Handle::parse_hex(&t.value).unwrap()].as_str()).collect();
    assert_eq!(linked, ["TAG", "Tag"]);
}

#[test]
fn a_dictionary_stays_when_the_block_it_was_read_with_is_renamed() {
    // `TAG`'s record has a dictionary of its own: both spellings came with one.
    let src = two_spellings_dxf("", "").replacen("5 A0\n330 1\n", "5 A0\n102 {ACAD_XDICTIONARY\n360 E0\n102 }\n330 1\n", 1).replacen(
        "0 ENDSEC\n0 EOF\n",
        "0 DICTIONARY\n5 E0\n330 A0\n100 AcDbDictionary\n280 1\n281 1\n3 ACME_NOTE\n360 E1\n\
             0 XRECORD\n5 E1\n330 E0\n100 AcDbXrecord\n280 1\n1 T-02 note\n0 ENDSEC\n0 EOF\n",
        1,
    );
    // Another program's group may name a block ahead of the dictionary's owner.
    let grouped = src.replacen("5 E0\n330 A0\n", "5 E0\n102 {ACME\n330 A0\n2 marker\n102 }\n330 A0\n", 1);
    assert_ne!(src, grouped);
    // As in a file AutoCAD wrote, the owner is also in the dictionary's reactors.
    let with_reactors = src.replacen("5 E0\n330 A0\n", "5 E0\n102 {ACAD_REACTORS\n330 A0\n102 }\n330 A0\n", 1);
    assert_ne!(src, with_reactors);
    let note = |s: &Session| note_and_xdata(&saved_and_read(s), "Tag").0;
    // The dictionary's reactor and its owner.
    let around = |s: &Session| named_blocks(s, ("3", "ACME_NOTE"), "330");
    let mut s = open_two_spellings(&with_reactors);
    for (from, to) in [("TAG", "Plain"), ("Plain", "Other")] {
        s.execute("rename", &json!({ "table": "block", "from": from, "to": to })).unwrap();
        assert_eq!(around(&s), ["Tag", "Tag"], "after the rename to {to}");
        assert_eq!(note(&s).as_deref(), Some("T-02 note"));
    }
    for src in [src, grouped] {
        let mut s = open_two_spellings(&src);
        assert_eq!(note(&s).as_deref(), Some("T-02 note"));
        s.execute("rename", &json!({ "table": "block", "from": "TAG", "to": "Plain" })).unwrap();
        assert_eq!(note(&s).as_deref(), Some("T-02 note"), "it stays with the shared name");
        s.execute("rename", &json!({ "table": "block", "from": "Plain", "to": "Other" })).unwrap();
        assert_eq!(note(&s).as_deref(), Some("T-02 note"), "also after a further rename");
    }
}
