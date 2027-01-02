//! Saving gives table records and blocks the handles the file read had, and only while they are
//! those records: RENAME and BIND take a handle along, a removed record's handle is not given to
//! a later one of its name, UNDO brings it back, and WBLOCK's new file numbers its own.

use std::collections::{BTreeMap, BTreeSet};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::set_image_decoder;
use serde_json::json;

use crate::temp_dir::TempDir;

/// A drawing as another program might save it: layer Walls (1A0), block Door (1A3, its BLOCK
/// 1A5), a line on Walls (30C) whose xdata names that layer, and a reference to Door (30D).
/// Synthetic.
const FILE: &str = "0 SECTION|2 HEADER|9 $ACADVER|1 AC1032|9 $HANDSEED|5 400|0 ENDSEC|0 SECTION|2 TABLES|\
0 TABLE|2 LAYER|5 2|330 0|100 AcDbSymbolTable|70 2|\
0 LAYER|5 10|330 2|100 AcDbSymbolTableRecord|100 AcDbLayerTableRecord|2 0|70 0|62 7|6 Continuous|\
0 LAYER|5 1A0|330 2|100 AcDbSymbolTableRecord|100 AcDbLayerTableRecord|2 Walls|70 0|62 3|6 Continuous|0 ENDTAB|\
0 TABLE|2 APPID|5 9|330 0|100 AcDbSymbolTable|70 1|\
0 APPID|5 1A2|330 9|100 AcDbSymbolTableRecord|100 AcDbRegAppTableRecord|2 ACME|70 0|0 ENDTAB|\
0 TABLE|2 BLOCK_RECORD|5 1|330 0|100 AcDbSymbolTable|70 1|\
0 BLOCK_RECORD|5 1F|330 1|100 AcDbSymbolTableRecord|100 AcDbBlockTableRecord|2 *Model_Space|\
0 BLOCK_RECORD|5 1A3|330 1|100 AcDbSymbolTableRecord|100 AcDbBlockTableRecord|2 Door|0 ENDTAB|0 ENDSEC|\
0 SECTION|2 BLOCKS|\
0 BLOCK|5 20|330 1F|100 AcDbEntity|8 0|100 AcDbBlockBegin|2 *Model_Space|70 0|10 0|20 0|30 0|3 *Model_Space|\
0 ENDBLK|5 21|330 1F|100 AcDbEntity|8 0|100 AcDbBlockEnd|\
0 BLOCK|5 1A5|330 1A3|100 AcDbEntity|8 0|100 AcDbBlockBegin|2 Door|70 0|10 0|20 0|30 0|3 Door|\
0 LINE|5 30B|330 1A3|100 AcDbEntity|8 0|100 AcDbLine|10 0|20 0|30 0|11 1|21 0|31 0|\
0 ENDBLK|5 1A6|330 1A3|100 AcDbEntity|8 0|100 AcDbBlockEnd|0 ENDSEC|\
0 SECTION|2 ENTITIES|\
0 LINE|5 30C|330 1F|100 AcDbEntity|8 Walls|100 AcDbLine|10 0|20 0|30 0|11 10|21 0|31 0|1001 ACME|1005 1A0|\
0 INSERT|5 30D|330 1F|100 AcDbEntity|8 0|100 AcDbBlockReference|2 Door|10 5|20 5|30 0|\
0 ENDSEC|0 EOF|";

fn session() -> Session {
    open(FILE)
}

/// A session on the drawing `file` (lines of `code value`, separated by `|`) holds.
fn open(file: &str) -> Session {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let groups = file.split('|').filter_map(|g| g.split_once(' '));
    let text: String = groups.map(|(code, value)| format!("{code}\n{value}\n")).collect();
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(text.as_bytes()).unwrap(), "kept", None);
    s
}

/// A DXF text's records: the type, the name (first group 2), the record's own handle (its first 5
/// or 105 outside 102 groups and before any xdata) and all its groups.
fn records(text: &str) -> Vec<(String, String, String, Vec<(i32, String)>)> {
    let mut lines = text.lines();
    let mut out: Vec<(String, String, String, Vec<(i32, String)>)> = Vec::new();
    let mut header = false;
    let (mut open, mut xdata) = (false, false);
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        let (code, value) = (code.trim().parse::<i32>().unwrap(), value.trim().to_string());
        if code == 0 {
            header = false;
            (open, xdata) = (false, false);
            out.push((value.clone(), String::new(), String::new(), Vec::new()));
        }
        header |= code == 2 && value == "HEADER";
        let Some(r) = out.last_mut() else { continue };
        r.3.push((code, value.clone()));
        xdata |= code >= 1000;
        match code {
            102 => open = value.starts_with('{'),
            2 if r.1.is_empty() => r.1 = value,
            5 | 105 if !open && !xdata && !header && r.2.is_empty() => r.2 = value,
            _ => {}
        }
    }
    out
}

fn saved(s: &Session) -> String {
    cadcraft_io::write_dxf(s.doc().unwrap())
}

/// The handle of the record of type `kind` named `name`.
fn handle(text: &str, kind: &str, name: &str) -> String {
    records(text).into_iter().find(|r| r.0 == kind && r.1.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("no {kind} {name}")).2
}

/// The handle the line's xdata names.
fn linked(text: &str) -> String {
    records(text).iter().flat_map(|r| &r.3).find(|g| g.0 == 1005).expect("1005").1.clone()
}

/// No handle twice, and the next free handle above all of them.
fn assert_numbered(text: &str) {
    let mut seen = BTreeSet::new();
    for r in records(text).into_iter().filter(|r| !r.2.is_empty()) {
        assert!(seen.insert(u64::from_str_radix(&r.2, 16).unwrap()), "handle {} twice ({} {})", r.2, r.0, r.1);
    }
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.iter().position(|l| *l == "$HANDSEED").expect("$HANDSEED");
    let seed = u64::from_str_radix(lines[at + 2], 16).unwrap();
    assert!(seen.iter().all(|h| *h < seed), "a handle at or above $HANDSEED {seed:X}");
}

fn walls_and_door(text: &str, layer: &str, block: &str) -> [String; 3] {
    [handle(text, "LAYER", layer), handle(text, "BLOCK_RECORD", block), handle(text, "BLOCK", block)]
}

const AS_READ: [&str; 3] = ["1A0", "1A3", "1A5"];

#[test]
fn a_renamed_record_keeps_its_handle() {
    let mut s = session();
    assert_eq!(walls_and_door(&saved(&s), "Walls", "Door"), AS_READ);
    s.execute("rename", &json!({ "table": "layer", "from": "Walls", "to": "Partitions" })).unwrap();
    s.execute("rename", &json!({ "table": "block", "from": "Door", "to": "Gate" })).unwrap();
    let out = saved(&s);
    assert_eq!(walls_and_door(&out, "Partitions", "Gate"), AS_READ);
    assert_eq!(linked(&out), "1A0");
    assert_numbered(&out);
    // A change of case only.
    s.execute("rename", &json!({ "table": "layer", "from": "Partitions", "to": "PARTITIONS" })).unwrap();
    s.execute("rename", &json!({ "table": "block", "from": "Gate", "to": "GATE" })).unwrap();
    assert_eq!(walls_and_door(&saved(&s), "PARTITIONS", "GATE"), AS_READ);
    // Undo, back to the names the file had.
    for _ in 0..4 {
        s.execute("undo", &json!({})).unwrap();
    }
    assert_eq!(walls_and_door(&saved(&s), "Walls", "Door"), AS_READ);
}

/// Erases what uses Walls and Door, then removes both with PURGE, or Walls with LAYDEL.
fn remove(s: &mut Session, with_laydel: bool) {
    if with_laydel {
        s.execute("laydel", &json!({ "name": "Walls" })).unwrap();
        s.execute("erase", &json!({ "handles": ["30D"] })).unwrap();
    } else {
        s.execute("erase", &json!({ "handles": ["30C", "30D"] })).unwrap();
        s.execute("purge", &json!({ "type": "layers" })).unwrap();
    }
    s.execute("purge", &json!({ "type": "blocks" })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.layer("Walls").is_none() && d.block("Door").is_none(), "removed");
}

#[test]
fn a_removed_records_handle_is_not_given_to_a_new_one() {
    for with_laydel in [false, true] {
        let mut s = session();
        remove(&mut s, with_laydel);
        s.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
        let line = s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap()["handles"][0].clone();
        s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [line] })).unwrap();
        let out = saved(&s);
        for (new, old) in walls_and_door(&out, "Walls", "Door").iter().zip(AS_READ) {
            assert_ne!(new, old, "with_laydel: {with_laydel}");
        }
        assert_numbered(&out);
    }
}

#[test]
fn undo_of_a_removal_gives_the_handles_back() {
    let mut s = session();
    remove(&mut s, false);
    for _ in 0..3 {
        s.execute("undo", &json!({})).unwrap();
    }
    assert_eq!(walls_and_door(&saved(&s), "Walls", "Door"), AS_READ);
}

/// The unnamed style of a shape file goes with the last linetype that uses the file: purging one of
/// two keeps its handle, purging the last gives it up so a linetype loaded again gets a new one,
/// and UNDO brings it back.
#[test]
fn a_shape_files_style_gives_its_handle_up_with_its_last_linetype() {
    let dir = TempDir::new("handles-shape");
    let mut s = session();
    s.execute("linetype", &json!({ "load": "SOFT_INSULATION_100" })).unwrap();
    // A second linetype of the same shape file.
    let d = s.doc_mut().unwrap();
    let mut second = d.linetype("SOFT_INSULATION_100").expect("loaded").clone();
    second.name = "SOFT_TWO".into();
    d.linetypes.push(second);
    let file = reopened(&mut s, &dir, "a.dxf");
    let shape_styles = |text: &str| -> Vec<String> { records(text).into_iter().filter(|r| r.0 == "STYLE" && r.1.is_empty()).map(|r| r.2).collect() };
    let old = shape_styles(&file);
    assert_eq!(old.len(), 1, "one style for the file");
    let purge = |s: &mut Session, name: &str| s.execute("purge", &json!({ "type": "linetypes", "names": name })).unwrap();
    purge(&mut s, "SOFT_TWO");
    assert_eq!(shape_styles(&saved(&s)), old, "the other linetype still uses the file");
    purge(&mut s, "SOFT_INSULATION_100");
    assert!(s.doc().unwrap().linetype("SOFT_INSULATION_100").is_none(), "purged");
    s.execute("linetype", &json!({ "load": "SOFT_INSULATION_100" })).unwrap();
    let out = saved(&s);
    let new = shape_styles(&out);
    assert!(new.len() == 1 && new != old, "{old:?} {new:?}");
    assert_numbered(&out);
    for _ in 0..2 {
        s.execute("undo", &json!({})).unwrap();
    }
    let back = saved(&s);
    assert_eq!(shape_styles(&back), old);
    assert_numbered(&back);
}

/// WBLOCK writes another drawing: its records get new handles, and what another program's xdata
/// points at is followed there.
#[test]
fn wblock_numbers_the_new_file_and_keeps_its_links() {
    let dir = TempDir::new("handles-kept");
    let mut s = session();
    for (i, params) in [json!({ "handles": ["30C"] }), json!({ "name": "*" })].into_iter().enumerate() {
        let path = dir.path_str(&format!("part{i}.dxf"));
        let mut p = params;
        p["path"] = json!(path);
        s.execute("wblock", &p).unwrap();
        let out = std::fs::read_to_string(&path).unwrap();
        assert_eq!(linked(&out), handle(&out, "LAYER", "Walls"), "{i}");
        assert_ne!(handle(&out, "LAYER", "Walls"), "1A0", "{i}");
        assert_numbered(&out);
    }
    let path = dir.path_str("layout.dxf");
    s.execute("layout.saveas", &json!({ "path": path, "name": "Layout1" })).unwrap();
    let out = std::fs::read_to_string(&path).unwrap();
    assert_ne!(handle(&out, "LAYER", "0"), "10");
    assert_numbered(&out);
}

/// BIND renames an external reference's layers, and their handles go along.
#[test]
fn a_bound_layer_keeps_its_handle() {
    let dir = TempDir::new("handles-bind");
    let mut s = session();
    let part = dir.path_str("part.dxf");
    std::fs::write(&part, saved(&s)).unwrap();
    s.new_drawing(true);
    s.execute("xattach", &json!({ "path": part, "name": "PART", "at": [0, 0] })).unwrap();
    let host = dir.path_str("host.dxf");
    std::fs::write(&host, saved(&s)).unwrap();
    s.execute("open", &json!({ "path": host })).unwrap();
    let before = handle(&saved(&s), "LAYER", "PART|Walls");
    assert_eq!(before, handle(&std::fs::read_to_string(&host).unwrap(), "LAYER", "PART|Walls"), "opened and saved");
    s.execute("-xref", &json!({ "option": "bind", "names": "PART" })).unwrap();
    let out = saved(&s);
    assert_eq!(handle(&out, "LAYER", "PART$0$Walls"), before);
    assert_numbered(&out);
}

/// The handle the dictionary entry named `name` points at.
fn entry(text: &str, name: &str) -> String {
    let dictionaries = records(text).into_iter().filter(|r| r.0 == "DICTIONARY");
    let found = dictionaries.flat_map(|r| r.3.windows(2).map(<[_]>::to_vec).collect::<Vec<_>>()).find(|w| w[0].0 == 3 && w[0].1 == name);
    found.unwrap_or_else(|| panic!("no entry {name}"))[1].1.clone()
}

/// The session's drawing, saved to `file` in `dir` and opened from there.
fn reopened(s: &mut Session, dir: &TempDir, file: &str) -> String {
    let path = dir.path_str(file);
    std::fs::write(&path, saved(s)).unwrap();
    s.execute("open", &json!({ "path": path })).unwrap();
    std::fs::read_to_string(&path).unwrap()
}

#[test]
fn an_insert_type_bind_leaves_the_hosts_own_layer_its_handle() {
    let dir = TempDir::new("handles-bind-insert");
    let mut s = session();
    let part = dir.path_str("part.dxf");
    std::fs::write(&part, saved(&s)).unwrap();
    s.execute("xattach", &json!({ "path": part, "name": "PART", "at": [0, 0] })).unwrap();
    let own = handle(&reopened(&mut s, &dir, "host.dxf"), "LAYER", "Walls");
    s.execute("-xref", &json!({ "option": "bind", "names": "PART", "insert": true })).unwrap();
    let out = saved(&s);
    assert_eq!(handle(&out, "LAYER", "Walls"), own);
    assert_numbered(&out);
}

#[test]
fn layout_and_group_renames_take_their_handles_along() {
    let dir = TempDir::new("handles-layout");
    let mut s = session();
    s.execute("group", &json!({ "name": "PAIR", "handles": ["30C", "30D"] })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    let (layout, group) = (entry(&file, "Layout1"), entry(&file, "PAIR"));
    s.execute("layout.rename", &json!({ "from": "Layout1", "to": "Plan" })).unwrap();
    s.execute("groupedit", &json!({ "name": "PAIR", "rename": "DUO" })).unwrap();
    let out = saved(&s);
    assert_eq!((entry(&out, "Plan"), entry(&out, "DUO")), (layout, group));
    assert_numbered(&out);
}

#[test]
fn renaming_a_viewport_configuration_moves_no_ucs_handle() {
    let dir = TempDir::new("handles-vport");
    let mut s = session();
    s.execute("ucs", &json!({ "option": "named", "action": "save", "name": "A" })).unwrap();
    s.execute("-vports", &json!({ "option": "save", "name": "A" })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    let ucs = handle(&file, "UCS", "A");
    s.execute("rename", &json!({ "table": "vport", "from": "A", "to": "B" })).unwrap();
    let out = saved(&s);
    assert_eq!((handle(&out, "UCS", "A"), handle(&out, "VPORT", "B")), (ucs, handle(&file, "VPORT", "A")));
    assert_numbered(&out);
}

/// A 1×1 PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

#[test]
fn a_new_image_takes_no_erased_images_handle() {
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let dir = TempDir::new("handles-image");
    let mut s = session();
    s.execute("imageattach", &json!({ "path": "a/map.png", "data": PNG })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    let definition = |text: &str| records(text).into_iter().find(|r| r.0 == "IMAGEDEF").expect("IMAGEDEF").2;
    let image = records(&file).into_iter().find(|r| r.0 == "IMAGE").expect("IMAGE").2;
    s.execute("erase", &json!({ "handles": [image] })).unwrap();
    s.execute("imageattach", &json!({ "path": "b/map.png", "data": PNG })).unwrap();
    let out = saved(&s);
    assert_ne!(definition(&out), definition(&file));
    assert_numbered(&out);
}

/// A drawing whose image definition `map` is of file b/map.png: the image as `map` of a/map.png,
/// pasted into `s` from a drawing of its own.
fn paste_another_map(s: &mut Session, dir: &TempDir) {
    let mut other = session();
    other.execute("imageattach", &json!({ "path": "b/map.png", "data": PNG })).unwrap();
    reopened(&mut other, dir, "b.dxf");
    let here = s.active;
    s.execute("open", &json!({ "path": dir.path_str("b.dxf") })).unwrap();
    let image = records(&saved(s)).into_iter().find(|r| r.0 == "IMAGE").expect("IMAGE").2;
    s.execute("copyclip", &json!({ "handles": [image] })).unwrap();
    s.active = here;
    s.execute("pasteclip", &json!({ "at": [2, 2] })).unwrap();
}

/// Each image definition's file and handle.
fn definitions(text: &str) -> BTreeMap<String, String> {
    let file = |r: &(String, String, String, Vec<(i32, String)>)| r.3.iter().find(|g| g.0 == 1).expect("path").1.clone();
    records(text).iter().filter(|r| r.0 == "IMAGEDEF").map(|r| (file(r), r.2.clone())).collect()
}

/// An image of a/map.png and then one of b/map.png pasted under the same name `map`: erased or not,
/// the first one's definition keeps its handle to itself.
fn second_file_under_one_name(erase: bool) {
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let dir = TempDir::new(if erase { "handles-image-erased" } else { "handles-image-both" });
    let mut s = session();
    s.execute("imageattach", &json!({ "path": "a/map.png", "data": PNG })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    let first = definitions(&file)["a/map.png"].clone();
    let image = records(&file).into_iter().find(|r| r.0 == "IMAGE").expect("IMAGE").2;
    // Inside a block, so that the pasted image is written first.
    if !erase {
        s.execute("block", &json!({ "name": "Sheet", "base": [0, 0], "handles": [image] })).unwrap();
    }
    paste_another_map(&mut s, &dir);
    if erase {
        s.execute("erase", &json!({ "handles": [image] })).unwrap();
    }
    let out = saved(&s);
    assert_ne!(definitions(&out)["b/map.png"], first);
    assert_numbered(&out);
}

#[test]
fn another_file_takes_no_erased_image_definitions_handle() {
    second_file_under_one_name(true);
}

#[test]
fn another_file_written_first_takes_no_image_definitions_handle() {
    second_file_under_one_name(false);
}

/// The handle of the drawing's image of the file `path`.
fn image_of(s: &Session, path: &str) -> String {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .find(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Image(i) if i.path == path))
        .unwrap_or_else(|| panic!("no image of {path}"))
        .handle
        .hex()
}

/// Erasing only the pasted image of another file under the same name leaves the first one's
/// definition as it was: its file is still there.
#[test]
fn erasing_only_the_pasted_image_keeps_the_first_definitions_handle() {
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let dir = TempDir::new("handles-image-pasted");
    let mut s = session();
    s.execute("imageattach", &json!({ "path": "a/map.png", "data": PNG })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    let first = definitions(&file)["a/map.png"].clone();
    paste_another_map(&mut s, &dir);
    let pasted = image_of(&s, "b/map.png");
    s.execute("erase", &json!({ "handles": [pasted] })).unwrap();
    let out = saved(&s);
    assert_eq!(definitions(&out)["a/map.png"], first);
    assert_numbered(&out);
}

/// Two image files under one name take the handle of no definition of another name: `site` is
/// as it was, and the pasted file's definition gets a new handle.
#[test]
fn a_shared_image_name_leaves_the_other_definitions_their_handles() {
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let dir = TempDir::new("handles-image-shared");
    let mut s = session();
    s.execute("imageattach", &json!({ "path": "a/map.png", "data": PNG })).unwrap();
    s.execute("imageattach", &json!({ "path": "c/site.png", "data": PNG })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    let before = definitions(&file);
    assert_eq!(before.len(), 2);
    paste_another_map(&mut s, &dir);
    let out = saved(&s);
    let after = definitions(&out);
    assert_eq!(after["c/site.png"], before["c/site.png"]);
    assert!(before.values().all(|h| *h != after["b/map.png"]), "{before:?} {after:?}");
    assert_numbered(&out);
}

/// UNDO of a paste puts the earlier drawing back as it was: the file that lost its image under the
/// shared name is not a removal of the first one's definition, so its handle stays and the drawing
/// is as clean as the one saved.
#[test]
fn undo_of_a_paste_under_a_shared_image_name_keeps_the_definitions_handle() {
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let dir = TempDir::new("handles-image-undo");
    let mut s = session();
    s.execute("imageattach", &json!({ "path": "a/map.png", "data": PNG })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    let first = definitions(&file)["a/map.png"].clone();
    paste_another_map(&mut s, &dir);
    s.execute("undo", &json!({})).unwrap();
    let out = saved(&s);
    assert_eq!(definitions(&out)["a/map.png"], first);
    assert!(!s.state().unwrap().is_dirty(), "the drawing is the one that was opened");
    assert_numbered(&out);
}

/// Layers Walls and B, each with an extension dictionary of another program.
fn with_dictionaries() -> String {
    let dictionary = |h: &str| format!("102 {{ACAD_XDICTIONARY|360 {h}|102 }}|");
    let note = |dict: &str, owner: &str, record: &str, text: &str| {
        format!(
            "0 DICTIONARY|5 {dict}|330 {owner}|100 AcDbDictionary|281 1|3 NOTE|360 {record}|\
             0 XRECORD|5 {record}|330 {dict}|100 AcDbXrecord|280 1|1 {text}|"
        )
    };
    let b =
        format!("0 LAYER|5 1A1|{}330 2|100 AcDbSymbolTableRecord|100 AcDbLayerTableRecord|2 B|70 0|62 4|6 Continuous|0 ENDTAB|", dictionary("1B1"));
    let objects = format!(
        "0 SECTION|2 OBJECTS|0 DICTIONARY|5 C|330 0|100 AcDbDictionary|281 1|{}{}0 ENDSEC|0 EOF|",
        note("1B0", "1A0", "1B2", "walls"),
        note("1B1", "1A1", "1B3", "b")
    );
    let text = FILE.replacen("0 LAYER|5 1A0|", &format!("0 LAYER|5 1A0|{}", dictionary("1B0")), 1);
    let text = text.replacen("62 3|6 Continuous|0 ENDTAB|", &format!("62 3|6 Continuous|{b}"), 1);
    text.replacen("0 EOF|", &objects, 1)
}

#[test]
fn a_dictionary_keeps_its_handle_when_its_owner_takes_a_removed_name() {
    let mut s = open(&with_dictionaries());
    s.execute("laydel", &json!({ "name": "Walls" })).unwrap();
    s.execute("rename", &json!({ "table": "layer", "from": "B", "to": "Walls" })).unwrap();
    let out = saved(&s);
    let note = records(&out).into_iter().find(|r| r.0 == "XRECORD" && r.3.contains(&(1, "b".into()))).expect("B's note");
    assert_eq!(note.2, "1B3");
    assert!(note.3.contains(&(330, "1B1".into())), "its dictionary: {:?}", note.3);
    assert_numbered(&out);
}

/// XCLIP Delete gives the filter's handles up, so a boundary made later gets new ones.
#[test]
fn a_new_clip_takes_no_deleted_clips_handles() {
    let dir = TempDir::new("handles-unclip");
    let mut s = session();
    let xclip = |s: &mut Session, option: &str, size: i32| {
        s.execute("xclip", &json!({ "handles": ["30D"], "option": option, "rectangle": [[0, 0], [size, size]] })).unwrap();
    };
    xclip(&mut s, "new", 10);
    let file = reopened(&mut s, &dir, "a.dxf");
    let filters = |text: &str| -> Vec<String> { records(text).into_iter().filter(|r| r.0 == "SPATIAL_FILTER").map(|r| r.2).collect() };
    let old = filters(&file);
    assert_eq!(old.len(), 1);
    xclip(&mut s, "delete", 10);
    xclip(&mut s, "new", 5);
    let out = saved(&s);
    let new = filters(&out);
    assert!(new.len() == 1 && new != old, "{old:?} {new:?}");
    assert_numbered(&out);
}

#[test]
fn a_clipped_reference_keeps_its_dictionaries() {
    let dir = TempDir::new("handles-clip");
    let mut s = session();
    s.execute("xclip", &json!({ "handles": ["30D"], "option": "new", "rectangle": [[0, 0], [10, 10]] })).unwrap();
    let file = reopened(&mut s, &dir, "a.dxf");
    for y in 0..20 {
        s.execute("line", &json!({ "points": [[0, y], [1, y]] })).unwrap();
    }
    let out = saved(&s);
    let clip = |text: &str| -> Vec<(String, String)> {
        records(text).into_iter().filter(|r| matches!(r.0.as_str(), "DICTIONARY" | "SPATIAL_FILTER")).map(|r| (r.0, r.2)).collect()
    };
    let lost: Vec<_> = clip(&file).into_iter().filter(|r| !clip(&out).contains(r)).collect();
    assert!(lost.is_empty(), "renumbered {lost:?}");
    assert_numbered(&out);
}
