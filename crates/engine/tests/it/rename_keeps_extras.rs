//! RENAME keeps what a renamed layer, block or style carries beyond what CADCraft models, as
//! AutoCAD does: other applications' xdata, its extension dictionary and reactors. A renamed
//! dynamic block stays dynamic, and saving writes the kept data on the new name.

use cadcraft_engine::Session;
use cadcraft_engine::doc::Drawing;
use cadcraft_engine::doc::dynblock::dynamic_block;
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
    let key = ("LAYER".to_string(), name.to_string());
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

/// The names of the block records the saved note's two references name.
fn referenced(s: &Session) -> Vec<String> {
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
    let note = records.iter().find(|r| r.contains(&("1", "W-01 note"))).unwrap();
    note.iter().filter(|g| g.0 == "340").map(|g| names.get(g.1).cloned().unwrap_or_default()).collect()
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
    let first = Some(vec!["ACME_BEGIN".to_string(), "first".to_string()]);
    s.execute("rename", &json!({ "table": "block", "from": "Tag", "to": "Gate" })).unwrap();
    let d = saved_and_read(&s);
    assert_eq!(note_and_xdata(&d, "Gate"), kept());
    assert_eq!(block_xdata(&d, "TAG"), first, "what came with TAG stays with TAG");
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
fn a_dictionary_stays_when_the_block_it_was_read_with_is_renamed() {
    // `TAG`'s record has a dictionary of its own: both spellings came with one.
    let src = two_spellings_dxf("", "").replacen("5 A0\n330 1\n", "5 A0\n102 {ACAD_XDICTIONARY\n360 E0\n102 }\n330 1\n", 1).replacen(
        "0 ENDSEC\n0 EOF\n",
        "0 DICTIONARY\n5 E0\n330 A0\n100 AcDbDictionary\n280 1\n281 1\n3 ACME_NOTE\n360 E1\n\
             0 XRECORD\n5 E1\n330 E0\n100 AcDbXrecord\n280 1\n1 T-02 note\n0 ENDSEC\n0 EOF\n",
        1,
    );
    let note = |s: &Session| note_and_xdata(&saved_and_read(s), "Tag").0;
    let mut s = open_two_spellings(&src);
    assert_eq!(note(&s).as_deref(), Some("T-02 note"));
    s.execute("rename", &json!({ "table": "block", "from": "TAG", "to": "Plain" })).unwrap();
    assert_eq!(note(&s).as_deref(), Some("T-02 note"), "it stays with the shared name");
    s.execute("rename", &json!({ "table": "block", "from": "Plain", "to": "Other" })).unwrap();
    assert_eq!(note(&s).as_deref(), Some("T-02 note"), "also after a further rename");
}
