//! What survives DXF open → save → reopen of data CADCraft does not model (#528): unknown
//! entities and objects, other applications' xdata, extension dictionaries, layer states, colour
//! books, hyperlinks, DICTIONARYVAR objects, XRECORDs and persistent reactors. One test per item.
//!
//! The fixture is synthetic, written from the public DXF Reference: a drawing as another program
//! might save it, with an application `ACME` that defines its own entity and object types.

use std::collections::HashMap;

use cadcraft_doc::{Drawing, EntityKind};
use cadcraft_io::{SaveOptions, Version, read_dxf, write_dxf, write_with};
use craft_dxf::{Tag, records, sections};

/// DXF text from lines of `code value` (the value may be empty).
fn dxf(src: &str) -> String {
    let mut out = String::new();
    for line in src.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (code, value) = line.split_once(' ').unwrap_or((line, ""));
        out.push_str(&format!("{code}\n{value}\n"));
    }
    out
}

const HEADER: &str = "
0 SECTION
2 HEADER
9 $ACADVER
1 AC1018
9 $HANDSEED
5 100
0 ENDSEC
0 SECTION
2 CLASSES
0 CLASS
1 ACME_WIDGET
2 AcmeWidget
3 AcmeApp
90 1025
280 0
281 1
0 CLASS
1 ACME_OBJECT
2 AcmeObject
3 AcmeApp
90 0
280 0
281 0
0 CLASS
1 DICTIONARYVAR
2 AcDbDictionaryVar
3 ObjectDBX Classes
90 0
280 0
281 0
0 ENDSEC
";

const TABLES: &str = "
0 SECTION
2 TABLES
0 TABLE
2 LAYER
5 2
102 {ACAD_XDICTIONARY
360 60
102 }
330 0
100 AcDbSymbolTable
70 2
0 LAYER
5 10
102 {ACAD_XDICTIONARY
360 63
102 }
330 2
100 AcDbSymbolTableRecord
100 AcDbLayerTableRecord
2 0
70 0
62 7
6 Continuous
0 LAYER
5 11
330 2
100 AcDbSymbolTableRecord
100 AcDbLayerTableRecord
2 WALLS
70 0
62 1
420 13382451
430 RAL$RAL 3020
6 Continuous
370 -3
1001 ACME
1000 layer-data
1070 7
0 ENDTAB
0 TABLE
2 UCS
5 3
330 0
100 AcDbSymbolTable
70 1
0 UCS
5 12
330 3
100 AcDbSymbolTableRecord
100 AcDbUCSTableRecord
2 TILTED
70 0
10 1
20 2
30 3
11 0
21 1
31 0
12 -1
22 0
32 0
79 0
146 5.5
0 ENDTAB
0 TABLE
2 APPID
5 4
330 0
100 AcDbSymbolTable
70 3
0 APPID
5 13
330 4
100 AcDbSymbolTableRecord
100 AcDbRegAppTableRecord
2 ACAD
70 0
0 APPID
5 14
330 4
100 AcDbSymbolTableRecord
100 AcDbRegAppTableRecord
2 ACME
70 0
0 APPID
5 15
330 4
100 AcDbSymbolTableRecord
100 AcDbRegAppTableRecord
2 PE_URL
70 0
0 ENDTAB
0 TABLE
2 BLOCK_RECORD
5 1
330 0
100 AcDbSymbolTable
70 3
0 BLOCK_RECORD
5 1F
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 *Model_Space
340 0
0 BLOCK_RECORD
5 1E
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 *Paper_Space
340 0
0 BLOCK_RECORD
5 1D
102 {ACAD_XDICTIONARY
360 65
102 }
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 DOOR
340 0
70 0
280 1
1001 ACME
1000 block-record-data
0 ENDTAB
0 ENDSEC
";

const BLOCKS: &str = "
0 SECTION
2 BLOCKS
0 BLOCK
5 20
330 1F
100 AcDbEntity
8 0
100 AcDbBlockBegin
2 *Model_Space
70 0
10 0
20 0
30 0
3 *Model_Space
1
0 ENDBLK
5 21
330 1F
100 AcDbEntity
8 0
100 AcDbBlockEnd
0 BLOCK
5 22
330 1E
100 AcDbEntity
67 1
8 0
100 AcDbBlockBegin
2 *Paper_Space
70 0
10 0
20 0
30 0
3 *Paper_Space
1
0 ENDBLK
5 23
330 1E
100 AcDbEntity
67 1
8 0
100 AcDbBlockEnd
0 BLOCK
5 24
330 1D
100 AcDbEntity
8 0
100 AcDbBlockBegin
2 DOOR
70 0
10 0
20 0
30 0
3 DOOR
1
4 A door leaf
1001 ACME
1000 block-entity-data
0 LINE
5 26
330 1D
100 AcDbEntity
8 0
100 AcDbLine
10 0
20 0
30 0
11 1
21 0
31 0
1001 ACME
1000 in-block
0 ACME_WIDGET
5 32
330 1D
100 AcDbEntity
8 0
100 AcDbAcmeWidget
10 0.5
20 0.5
30 0
1 widget-in-block
0 ENDBLK
5 25
330 1D
100 AcDbEntity
8 0
100 AcDbBlockEnd
0 ENDSEC
";

const ENTITIES: &str = "
0 SECTION
2 ENTITIES
0 LINE
5 2A
102 {ACAD_REACTORS
330 42
102 }
102 {ACAD_XDICTIONARY
360 2B
102 }
330 1F
100 AcDbEntity
8 WALLS
62 1
420 16711680
430 RAL$RAL 3000
440 33554559
100 AcDbLine
10 0
20 0
30 0
11 10
21 0
31 0
1001 ACME
1000 hello
1070 42
1005 42
1001 PE_URL
1000 https://example.com/spec
1002 {
1000 Specification
1002 {
1071 0
1002 }
1002 }
0 ACME_WIDGET
5 30
330 1F
100 AcDbEntity
8 WALLS
100 AcDbAcmeWidget
10 1
20 2
30 0
1 widget-in-model
340 42
341 11
0 ACME_WIDGET
5 31
330 1E
100 AcDbEntity
67 1
8 0
100 AcDbAcmeWidget
10 3
20 4
30 0
1 widget-in-paper
0 INSERT
5 33
330 1F
100 AcDbEntity
8 0
100 AcDbBlockReference
2 DOOR
10 5
20 5
30 0
0 IMAGE
5 34
102 {ACAD_REACTORS
330 52
102 }
330 1F
100 AcDbEntity
8 0
100 AcDbRasterImage
90 0
10 5
20 5
30 0
11 0.01
21 0
31 0
12 0
22 0.01
32 0
13 640
23 480
340 51
70 7
280 0
281 50
282 50
283 0
360 52
71 1
91 2
14 -0.5
24 -0.5
14 639.5
24 479.5
0 ENDSEC
";

const OBJECTS: &str = "
0 SECTION
2 OBJECTS
0 DICTIONARY
5 C
330 0
100 AcDbDictionary
281 1
3 ACAD_GROUP
350 D
3 ACAD_IMAGE_DICT
350 50
3 ACME_DATA
350 40
3 ACME_NESTED
350 41
3 AcDbVariableDictionary
350 43
0 DICTIONARY
5 D
102 {ACAD_REACTORS
330 C
102 }
330 C
100 AcDbDictionary
281 1
0 XRECORD
5 40
102 {ACAD_REACTORS
330 C
102 }
330 C
100 AcDbXrecord
280 1
1 top-level-xrecord
70 7
40 2.5
0 DICTIONARY
5 41
330 C
100 AcDbDictionary
281 1
3 INNER
350 42
0 ACME_OBJECT
5 42
102 {ACAD_REACTORS
330 41
330 2A
102 }
330 41
100 AcDbAcmeObject
1 nested-object
340 2A
341 11
0 DICTIONARY
5 43
330 C
100 AcDbDictionary
281 1
3 ACMEVAR
350 44
0 DICTIONARYVAR
5 44
102 {ACAD_REACTORS
330 43
102 }
330 43
100 DictionaryVariables
280 0
1 var-value
0 DICTIONARY
5 2B
330 2A
100 AcDbDictionary
280 1
281 1
3 ACME_XREC
360 2D
0 XRECORD
5 2D
330 2B
100 AcDbXrecord
280 1
1 entity-xdict-data
0 DICTIONARY
5 60
330 2
100 AcDbDictionary
281 1
3 ACAD_LAYERSTATES
360 61
0 DICTIONARY
5 61
330 60
100 AcDbDictionary
281 1
3 Plan
350 62
0 XRECORD
5 62
102 {ACAD_REACTORS
330 61
102 }
330 61
100 AcDbXrecord
280 1
91 2047
301 Plan
290 0
302 0
330 11
90 8
62 1
370 -3
1 Normal
440 0
0 DICTIONARY
5 63
330 10
100 AcDbDictionary
281 1
3 ACME_LAYER
360 64
0 XRECORD
5 64
330 63
100 AcDbXrecord
1 layer-xdict-data
0 DICTIONARY
5 65
330 1D
100 AcDbDictionary
281 1
3 ACME_BLOCK
360 66
0 XRECORD
5 66
330 65
100 AcDbXrecord
1 block-xdict-data
0 DICTIONARY
5 50
330 C
100 AcDbDictionary
281 1
3 logo
350 51
0 IMAGEDEF
5 51
102 {ACAD_REACTORS
330 50
330 52
102 }
330 50
100 AcDbRasterImageDef
90 0
1 images/logo.png
10 640
20 480
11 0.25
21 0.25
280 1
281 5
0 IMAGEDEF_REACTOR
5 52
330 34
100 AcDbRasterImageDefReactor
90 2
330 34
0 ENDSEC
0 EOF
";

fn fixture() -> String {
    dxf(&[HEADER, TABLES, BLOCKS, ENTITIES, OBJECTS].concat())
}

/// A written file, record by record: (section, record type, groups after the `0`).
struct Out {
    recs: Vec<(String, String, Vec<Tag>)>,
}

impl Out {
    fn new(text: &str) -> Out {
        let tags = craft_dxf::parse(text.as_bytes()).expect("parse written DXF");
        let mut recs = Vec::new();
        for s in sections(&tags) {
            for (k, t) in records(&s.tags) {
                recs.push((s.name.clone(), k, t));
            }
        }
        Out { recs }
    }
    fn of(&self, kind: &str) -> Vec<&[Tag]> {
        self.recs.iter().filter(|(_, k, _)| k == kind).map(|(_, _, t)| t.as_slice()).collect()
    }
    fn in_section(&self, section: &str, kind: &str) -> Vec<&[Tag]> {
        self.recs.iter().filter(|(s, k, _)| s == section && k == kind).map(|(_, _, t)| t.as_slice()).collect()
    }
    /// The record with handle `h` (group 5, or 105 for DIMSTYLE): (type, groups).
    fn handle(&self, h: &str) -> Option<(&str, &[Tag])> {
        self.recs
            .iter()
            .find(|(_, _, t)| t.iter().any(|x| (x.code == 5 || x.code == 105) && x.str().eq_ignore_ascii_case(h)))
            .map(|(_, k, t)| (k.as_str(), t.as_slice()))
    }
    /// The table record or block record of type `kind` named `name`.
    fn named(&self, kind: &str, name: &str) -> &[Tag] {
        self.of(kind).into_iter().find(|t| s(t, 2).eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("no {kind} {name}"))
    }
    fn root(&self) -> &[Tag] {
        self.in_section("OBJECTS", "DICTIONARY").into_iter().next().expect("named object dictionary")
    }
    /// The object a dictionary maps `key` to.
    fn entry(&self, dict: &[Tag], key: &str) -> Option<(&str, &[Tag])> {
        let h = entries(dict).into_iter().find(|(k, _)| k == key)?.1;
        self.handle(&h)
    }
    /// Every handle reference (330/340/350/360 groups, 102 groups and 1005 xdata) that is not
    /// null and names no record of the file.
    fn dangling(&self) -> Vec<String> {
        let handles: std::collections::HashSet<String> =
            self.recs.iter().flat_map(|(_, _, t)| t.iter().filter(|x| x.code == 5 || x.code == 105).map(|x| x.str().to_ascii_uppercase())).collect();
        let mut out = Vec::new();
        for (_, k, t) in &self.recs {
            for x in t.iter().filter(|x| matches!(x.code, 330..=369 | 1005)) {
                let v = x.str().to_ascii_uppercase();
                if v != "0" && !v.is_empty() && !handles.contains(&v) {
                    out.push(format!("{k} {} -> {v}", x.code));
                }
            }
        }
        out
    }
    fn counts(&self) -> HashMap<String, usize> {
        let mut m = HashMap::new();
        for (_, k, _) in &self.recs {
            *m.entry(k.clone()).or_insert(0) += 1;
        }
        m
    }
}

fn s(tags: &[Tag], code: i32) -> String {
    tags.iter().find(|t| t.code == code).map(Tag::str).unwrap_or_default()
}

fn h(tags: &[Tag]) -> String {
    tags.iter().find(|t| t.code == 5 || t.code == 105).map(Tag::str).unwrap_or_default()
}

/// The owner: the first 330 outside `102` groups.
fn owner(tags: &[Tag]) -> String {
    let mut depth = 0;
    for t in tags {
        match (t.code, t.str().as_str()) {
            (102, v) if v.starts_with('{') => depth += 1,
            (102, "}") => depth -= 1,
            (330, v) if depth == 0 => return v.to_string(),
            _ => {}
        }
    }
    String::new()
}

/// The handles in a `102 {NAME` group.
fn group(tags: &[Tag], name: &str) -> Vec<String> {
    let start = tags.iter().position(|t| t.code == 102 && t.str() == format!("{{{name}"));
    let Some(start) = start else { return Vec::new() };
    tags[start + 1..].iter().take_while(|t| t.code != 102).map(Tag::str).collect()
}

/// Dictionary entries: (key, handle).
fn entries(tags: &[Tag]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut key = None;
    for t in tags {
        match t.code {
            3 => key = Some(t.str()),
            350 | 360 => {
                if let Some(k) = key.take() {
                    out.push((k, t.str()));
                }
            }
            _ => {}
        }
    }
    out
}

/// The xdata of application `app`: the groups after its `1001` up to the next application.
fn xdata(tags: &[Tag], app: &str) -> Vec<(i32, String)> {
    let Some(start) = tags.iter().position(|t| t.code == 1001 && t.str() == app) else { return Vec::new() };
    tags[start + 1..].iter().take_while(|t| t.code != 1001).map(|t| (t.code, t.str())).collect()
}

/// Read the fixture, save, reopen and save again: both saves.
fn saves(src: &str) -> (Drawing, Out, Out) {
    let d = read_dxf(src.as_bytes()).expect("read fixture");
    let first = write_dxf(&d);
    let d2 = read_dxf(first.as_bytes()).expect("reopen");
    let second = write_dxf(&d2);
    let d3 = read_dxf(second.as_bytes()).expect("reopen again");
    (d3, Out::new(&first), Out::new(&second))
}

fn entity_by_text<'a>(o: &'a Out, kind: &str, text: &str) -> &'a [Tag] {
    o.of(kind).into_iter().find(|t| s(t, 1) == text).unwrap_or_else(|| panic!("no {kind} `{text}`"))
}

#[test]
fn unknown_entities_in_model_paper_and_blocks_are_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        assert_eq!(o.of("ACME_WIDGET").len(), 3);
        let model = entity_by_text(o, "ACME_WIDGET", "widget-in-model");
        assert_eq!(owner(model), h(o.named("BLOCK_RECORD", "*Model_Space")));
        assert_eq!(s(model, 8), "WALLS");
        // Its pointers follow the objects they name.
        assert_eq!(o.handle(&s(model, 340)).map(|r| r.0), Some("ACME_OBJECT"));
        assert_eq!(o.handle(&s(model, 341)).map(|r| s(r.1, 2)), Some("WALLS".into()));
        let paper = entity_by_text(o, "ACME_WIDGET", "widget-in-paper");
        assert_eq!(s(paper, 67), "1");
        assert_eq!(owner(paper), h(o.named("BLOCK_RECORD", "*Paper_Space")));
        let in_block = entity_by_text(o, "ACME_WIDGET", "widget-in-block");
        assert_eq!(owner(in_block), h(o.named("BLOCK_RECORD", "DOOR")));
        // It keeps its place in the drawing order: after the line, before the block reference.
        let order: Vec<String> = o.in_section("ENTITIES", "LINE").into_iter().chain(o.in_section("ENTITIES", "ACME_WIDGET")).map(h).collect();
        let pos = |x: &str| o.recs.iter().position(|(_, _, t)| h(t) == x);
        assert!(order.contains(&"30".to_string()) && pos("2A") < pos("30") && pos("30") < pos("33"), "order");
        // Its class is declared.
        assert!(o.of("CLASS").iter().any(|c| s(c, 1) == "ACME_WIDGET"), "ACME_WIDGET class");
    }
}

#[test]
fn unknown_entity_keeps_an_applications_own_102_group() {
    let widget = "0 ACME_WIDGET\n5 30\n";
    let groups = "102 {ACME_DATA\n300 payload\n340 42\n102 }\n102 {ACAD_REACTORS\n330 42\n102 }\n";
    let entities = ENTITIES.replace(widget, &format!("{widget}{groups}"));
    assert_ne!(entities, ENTITIES, "fixture edit");
    let (_, a, b) = saves(&dxf(&[HEADER, TABLES, BLOCKS, &entities, OBJECTS].concat()));
    for o in [&a, &b] {
        let model = entity_by_text(o, "ACME_WIDGET", "widget-in-model");
        let data = group(model, "ACME_DATA");
        assert_eq!(data.len(), 2, "{data:?}");
        assert_eq!(data[0], "payload");
        assert_eq!(o.handle(&data[1]).map(|r| r.0), Some("ACME_OBJECT"), "a handle in the group follows its object");
        // Recognised groups are regenerated once, not copied beside the regenerated ones.
        let opened = |name: &str| model.iter().filter(|t| t.code == 102 && t.str() == format!("{{{name}")).count();
        assert_eq!(opened("ACME_DATA"), 1);
        assert_eq!(opened("ACAD_REACTORS"), 1, "the reactor group is kept exactly once");
    }
}

#[test]
fn unknown_entity_ends_a_102_group_at_a_named_closer() {
    let widget = "0 ACME_WIDGET\n5 30\n";
    let entities = ENTITIES.replace(widget, &format!("{widget}102 {{ACME_DATA\n300 payload\n102 ACME_DATA}}\n"));
    assert_ne!(entities, ENTITIES, "fixture edit");
    let (_, a, b) = saves(&dxf(&[HEADER, TABLES, BLOCKS, &entities, OBJECTS].concat()));
    for o in [&a, &b] {
        let model = entity_by_text(o, "ACME_WIDGET", "widget-in-model");
        assert!(model.iter().any(|t| t.code == 102 && t.str() == "ACME_DATA}"), "the closer is kept");
        // The tags after the group are the entity's own again, not copied beside the written ones.
        assert_eq!(model.iter().filter(|t| t.code == 330).count(), 1, "one owner");
        assert_eq!(model.iter().filter(|t| t.code == 8).count(), 1, "one layer");
    }
}

/// Any 102 value that doesn't open a group ends it, as in the scans of the written tags, so a `5`
/// after one is the entity's own (dropped for the written handle), not group data.
#[test]
fn unknown_entity_ends_a_102_group_at_any_102_value_that_opens_none() {
    let widget = "0 ACME_WIDGET\n5 30\n";
    let entities = ENTITIES.replace(widget, &format!("{widget}102 {{ACME_DATA\n300 payload\n102 opaque\n5 DEADBEEF\n102 }}\n"));
    assert_ne!(entities, ENTITIES, "fixture edit");
    let (_, a, b) = saves(&dxf(&[HEADER, TABLES, BLOCKS, &entities, OBJECTS].concat()));
    for o in [&a, &b] {
        let model = entity_by_text(o, "ACME_WIDGET", "widget-in-model");
        assert_eq!(group(model, "ACME_DATA"), ["payload"]);
        assert_eq!(model.iter().filter(|t| t.code == 5).count(), 1, "one handle");
        assert!(!model.iter().any(|t| t.str() == "DEADBEEF"), "the handle after the group is not written");
        assert_eq!(model.iter().filter(|t| t.code == 330).count(), 1, "one owner");
    }
}

/// The DWG bridge's reader skips a group it doesn't know up to a plain `102 }`, so neither a named
/// closer nor a missing one may hide the entities that follow.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dwg_keeps_the_entities_after_an_unknown_entity_with_a_102_group() {
    cadcraft_io::dwg_worker::allow_in_process();
    let widget = "0 ACME_WIDGET\n5 30\n";
    for closer in ["102 ACME_DATA}\n", ""] {
        let entities = ENTITIES.replace(widget, &format!("{widget}102 {{ACME_DATA\n300 payload\n{closer}"));
        assert_ne!(entities, ENTITIES, "fixture edit");
        let d = read_dxf(dxf(&[HEADER, TABLES, BLOCKS, &entities, OBJECTS].concat()).as_bytes()).expect("read fixture");
        let back = cadcraft_io::read(&cadcraft_io::write(&d, "x.dwg").expect("write DWG"), "x.dwg").expect("read DWG");
        assert!(back.model.iter().any(|e| matches!(e.kind, EntityKind::Insert(_))), "the block reference after the widget");
        if closer.is_empty() {
            let o = Out::new(&write_dxf(&d));
            let model = entity_by_text(&o, "ACME_WIDGET", "widget-in-model");
            assert!(model.iter().rfind(|t| t.code == 102).is_some_and(|t| t.str() == "}"), "a DXF save closes the group");
        }
    }
}

/// The reactors and extension dictionary groups are recognised in any case, so their handles are
/// kept and written again under the usual names.
#[test]
fn lowercase_reactor_and_extension_dictionary_groups_are_kept() {
    let widget = "0 ACME_WIDGET\n5 30\n";
    let entities = ENTITIES
        .replacen("{ACAD_REACTORS", "{acad_reactors", 1)
        .replacen("{ACAD_XDICTIONARY", "{acad_xdictionary", 1)
        .replace(widget, &format!("{widget}102 {{acad_reactors\n330 42\n102 }}\n"));
    assert_eq!(entities.matches("{acad_").count(), 3, "fixture edit");
    let (_, a, b) = saves(&dxf(&[HEADER, TABLES, BLOCKS, &entities, OBJECTS].concat()));
    for o in [&a, &b] {
        let line = o.handle("2A").expect("line").1;
        let model = entity_by_text(o, "ACME_WIDGET", "widget-in-model");
        let cases = [(line, "ACAD_REACTORS", "ACME_OBJECT"), (line, "ACAD_XDICTIONARY", "DICTIONARY"), (model, "ACAD_REACTORS", "ACME_OBJECT")];
        for (record, name, kind) in cases {
            let handles = group(record, name);
            assert_eq!(handles.len(), 1, "{name}: {handles:?}");
            assert_eq!(o.handle(&handles[0]).map(|r| r.0), Some(kind), "{name}");
        }
    }
}

#[test]
fn unknown_objects_in_named_and_nested_dictionaries_are_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        let root = o.root();
        let (kind, x) = o.entry(root, "ACME_DATA").expect("ACME_DATA entry");
        assert_eq!(kind, "XRECORD");
        assert_eq!((s(x, 1), s(x, 70), s(x, 40)), ("top-level-xrecord".into(), "7".into(), "2.5".into()));
        assert_eq!(owner(x), h(root));
        let (kind, nested) = o.entry(root, "ACME_NESTED").expect("ACME_NESTED entry");
        assert_eq!(kind, "DICTIONARY");
        let (kind, obj) = o.entry(nested, "INNER").expect("INNER entry");
        assert_eq!(kind, "ACME_OBJECT");
        assert_eq!(s(obj, 1), "nested-object");
        assert_eq!(owner(obj), h(nested));
        assert!(o.of("CLASS").iter().any(|c| s(c, 1) == "ACME_OBJECT"), "ACME_OBJECT class");
        // CADCraft's own dictionaries are not doubled.
        let keys: Vec<String> = entries(root).into_iter().map(|e| e.0).collect();
        for k in ["ACAD_GROUP", "ACAD_IMAGE_DICT"] {
            assert_eq!(keys.iter().filter(|x| *x == k).count(), 1, "{k} in {keys:?}");
        }
    }
}

#[test]
fn foreign_xdata_on_entities_tables_and_blocks_is_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        let line = o.handle("2A").expect("line").1;
        let acme = xdata(line, "ACME");
        assert_eq!(acme.get(..2), Some(&[(1000, "hello".to_string()), (1070, "42".to_string())][..]));
        let target = acme.get(2).map(|x| x.1.clone()).unwrap_or_default();
        assert_eq!(o.handle(&target).map(|r| r.0), Some("ACME_OBJECT"), "1005 handle follows its object");
        assert_eq!(xdata(o.named("LAYER", "WALLS"), "ACME"), vec![(1000, "layer-data".into()), (1070, "7".into())]);
        assert_eq!(xdata(o.named("BLOCK_RECORD", "DOOR"), "ACME"), vec![(1000, "block-record-data".into())]);
        assert_eq!(xdata(o.named("BLOCK", "DOOR"), "ACME"), vec![(1000, "block-entity-data".into())]);
        let in_block = o.handle("26").expect("line in block").1;
        assert_eq!(xdata(in_block, "ACME"), vec![(1000, "in-block".into())]);
        // Every application used has its APPID record.
        let apps: Vec<String> = o.of("APPID").iter().map(|r| s(r, 2)).collect();
        for app in ["ACME", "PE_URL"] {
            assert_eq!(apps.iter().filter(|a| *a == app).count(), 1, "{app} in {apps:?}");
        }
    }
}

/// An xdata handle (1005) to an object the file no longer has (erased since) is data to the
/// application that wrote it: it is saved as read, like one to an object that is there and the
/// null handle (#4177).
#[test]
fn an_xdata_handle_to_no_object_is_saved_as_read() {
    let src = dxf("
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1018
        9 $HANDSEED
        5 80000
        0 ENDSEC
        0 SECTION
        2 ENTITIES
        0 LINE
        5 2A
        100 AcDbEntity
        8 0
        100 AcDbLine
        10 0
        20 0
        30 0
        11 10
        21 0
        31 0
        1001 APP
        1005 7FFF0
        1005 2A
        1005 0
        0 ENDSEC
        0 EOF
    ");
    let d = read_dxf(src.as_bytes()).expect("read");
    let read: Vec<(i32, String)> = ["7FFF0", "2A", "0"].iter().map(|h| (1005, h.to_string())).collect();
    for version in [Version::R2004, Version::R2013, Version::R2018] {
        let bytes = write_with(&d, "x.dxf", &SaveOptions { version: Some(version), binary: false }).expect("save");
        let o = Out::new(std::str::from_utf8(&bytes).expect("UTF-8"));
        assert_eq!(xdata(o.handle("2A").expect("line").1, "APP"), read, "{version:?}");
    }
}

/// An xdata handle (1005) to an attribute whose reference is erased since is saved as read, like one
/// to any erased object (#4177): only a table record or a block that is gone becomes the null handle.
#[test]
fn an_xdata_handle_to_an_erased_attribute_is_saved_as_read() {
    let src = dxf("
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1018
        9 $HANDSEED
        5 80000
        0 ENDSEC
        0 SECTION
        2 BLOCKS
        0 BLOCK
        5 20
        8 0
        2 B
        70 0
        10 0
        20 0
        30 0
        0 ENDBLK
        5 21
        8 0
        0 ENDSEC
        0 SECTION
        2 ENTITIES
        0 LINE
        5 2A
        100 AcDbEntity
        8 0
        100 AcDbLine
        10 0
        20 0
        30 0
        11 10
        21 0
        31 0
        1001 APP
        1005 50
        0 INSERT
        5 40
        100 AcDbEntity
        8 0
        100 AcDbBlockReference
        66 1
        2 B
        10 0
        20 0
        30 0
        0 ATTRIB
        5 50
        100 AcDbEntity
        8 0
        100 AcDbText
        10 0
        20 0
        30 0
        40 1
        1 V
        100 AcDbAttribute
        2 TAG
        70 0
        0 SEQEND
        5 51
        0 ENDSEC
        0 EOF
    ");
    let mut d = read_dxf(src.as_bytes()).expect("read");
    let line = cadcraft_doc::Handle::parse_hex("2A").expect("handle");
    let insert = cadcraft_doc::Handle::parse_hex("40").expect("handle");
    d.remove_entity(insert).expect("erase the reference");
    let read = vec![(1005, "50".to_string())];
    let o = Out::new(&write_dxf(&d));
    assert!(o.handle("40").is_none(), "the reference is erased");
    assert_eq!(xdata(o.handle(&line.hex()).expect("line").1, "APP"), read);
}

/// An xdata handle (1005) to an annotation scale that is deleted since is saved as read too: a
/// scale is an object, not a table record that a purge drops (#4177).
#[test]
fn an_xdata_handle_to_a_deleted_scale_is_saved_as_read() {
    let src = dxf("
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1021
        9 $HANDSEED
        5 80000
        0 ENDSEC
        0 SECTION
        2 ENTITIES
        0 LINE
        5 2A
        100 AcDbEntity
        8 0
        100 AcDbLine
        10 0
        20 0
        30 0
        11 10
        21 0
        31 0
        1001 APP
        1005 12
        0 ENDSEC
        0 SECTION
        2 OBJECTS
        0 DICTIONARY
        5 C
        330 0
        100 AcDbDictionary
        281 1
        3 ACAD_SCALELIST
        350 10
        0 DICTIONARY
        5 10
        330 C
        100 AcDbDictionary
        281 1
        3 A0
        350 11
        3 A1
        350 12
        0 SCALE
        5 11
        330 10
        100 AcDbScale
        70 0
        300 1:1
        140 1
        141 1
        290 1
        0 SCALE
        5 12
        330 10
        100 AcDbScale
        70 0
        300 1:2
        140 1
        141 2
        290 0
        0 ENDSEC
        0 EOF
    ");
    let mut d = read_dxf(src.as_bytes()).expect("read");
    let before = d.scales.len();
    d.scales.retain(|s| s.name != "1:2");
    assert_eq!(d.scales.len() + 1, before, "the scale is deleted");
    let o = Out::new(&write_dxf(&d));
    assert_eq!(xdata(o.handle("2A").expect("line").1, "APP"), vec![(1005, "12".to_string())]);
}

/// Arbitrary handles (320–329) in an XRECORD are the application's data, "taken as is" by the DXF
/// reference: one to no object of the file is saved as read, even above the file's own handles, and
/// one to an object of the file follows it (#4374).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_xrecords_arbitrary_handles_are_saved_as_read() {
    cadcraft_io::dwg_worker::allow_in_process();
    let src = dxf("
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1027
        0 ENDSEC
        0 SECTION
        2 ENTITIES
        0 ENDSEC
        0 SECTION
        2 OBJECTS
        0 DICTIONARY
        5 10
        330 0
        100 AcDbDictionary
        281 1
        3 DEMO
        350 11
        3 OTHER
        350 12
        0 XRECORD
        5 11
        330 10
        100 AcDbXrecord
        280 1
        320 BEEF
        325 CAFE
        326 0
        327 00beef
        328 12
        329 not a handle
        0 XRECORD
        5 12
        330 10
        100 AcDbXrecord
        280 1
        1 OTHER
        0 ENDSEC
        0 EOF
    ");
    let d = read_dxf(src.as_bytes()).expect("read");
    let first = write_dxf(&d);
    // Saved again after reopening too: the numbers CADCraft gives its own records may move.
    let second = write_dxf(&read_dxf(first.as_bytes()).expect("reopen"));
    let dwg = cadcraft_io::write(&d, "x.dwg").expect("save DWG");
    let through_dwg = write_dxf(&cadcraft_io::read(&dwg, "x.dwg").expect("read DWG"));
    for (route, saved) in [("saved", first), ("saved twice", second), ("through DWG", through_dwg)] {
        let o = Out::new(&saved);
        let records = o.of("XRECORD");
        let record = records.iter().find(|r| r.iter().any(|t| t.code == 320)).expect("the XRECORD");
        let values: Vec<String> = [320, 325, 326, 327, 329].iter().map(|c| s(record, *c)).collect();
        assert_eq!(values, ["BEEF", "CAFE", "0", "00beef", "not a handle"], "{route}");
        let (kind, named) = o.handle(&s(record, 328)).expect("the record 328 names");
        assert_eq!((kind, s(named, 1).as_str()), ("XRECORD", "OTHER"), "{route}: 328 follows its object");
    }
}

/// An arbitrary handle that names a layer or a block follows it, and is cleared once that is deleted:
/// the number it had goes to another record of the next file.
#[test]
fn an_arbitrary_handle_to_a_deleted_record_is_cleared() {
    let src = dxf("
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1027
        0 ENDSEC
        0 SECTION
        2 TABLES
        0 TABLE
        2 LAYER
        5 2
        70 2
        0 LAYER
        5 A0
        2 GONE
        70 0
        62 1
        6 CONTINUOUS
        0 LAYER
        5 A1
        2 STAYS
        70 0
        62 2
        6 CONTINUOUS
        0 ENDTAB
        0 ENDSEC
        0 SECTION
        2 OBJECTS
        0 DICTIONARY
        5 10
        330 0
        100 AcDbDictionary
        281 1
        3 DEMO
        350 11
        0 XRECORD
        5 11
        330 10
        100 AcDbXrecord
        280 1
        320 A0
        321 A1
        0 ENDSEC
        0 EOF
    ");
    // The file as CADCraft saves it: its records have the numbers the next save gives out again.
    let saved = write_dxf(&read_dxf(src.as_bytes()).expect("read"));
    let layer = |o: &Out, code: i32| {
        let records = o.of("XRECORD");
        let record = records.iter().find(|r| r.iter().any(|t| t.code == 320)).expect("the XRECORD");
        let value = s(record, code);
        o.handle(&value).map_or(value, |(_, named)| s(named, 2))
    };
    let o = Out::new(&saved);
    assert_eq!((layer(&o, 320).as_str(), layer(&o, 321).as_str()), ("GONE", "STAYS"));
    let mut d = read_dxf(saved.as_bytes()).expect("reopen");
    d.layers = d.layers.iter().filter(|l| l.name != "GONE").cloned().collect();
    let o = Out::new(&write_dxf(&d));
    assert_eq!((layer(&o, 320).as_str(), layer(&o, 321).as_str()), ("0", "STAYS"));
}

/// An arbitrary handle saved as read never becomes a reference: no record of the saved file has its
/// number, the APPIDs added last included, so a later save does not renumber it (#4374).
#[test]
fn an_arbitrary_handle_saved_as_read_names_no_record_of_the_file() {
    use cadcraft_doc::{Common, Space};
    use cadcraft_geom::Vec3;
    // The numbers the save gives its own records: from the source's next handle, plus headroom, up.
    let held: Vec<String> = (0x1000..0x1600).map(|h| format!("{h:X}")).collect();
    let values: String = held.iter().map(|h| format!("320 {h}\n")).collect();
    let src = dxf(&format!(
        "
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1027
        9 $HANDSEED
        5 100
        0 ENDSEC
        0 SECTION
        2 ENTITIES
        0 LINE
        5 2A
        100 AcDbEntity
        8 0
        100 AcDbLine
        10 0
        20 0
        30 0
        11 10
        21 0
        31 0
        1001 APP
        1000 text
        0 ENDSEC
        0 SECTION
        2 OBJECTS
        0 DICTIONARY
        5 10
        330 0
        100 AcDbDictionary
        281 1
        3 DEMO
        350 11
        0 XRECORD
        5 11
        330 10
        100 AcDbXrecord
        280 1
        {values}
        0 ENDSEC
        0 EOF
    "
    ));
    // Every value stays as read, except one that is now the number of a record: that one is cleared.
    let check = |saved: &str, held: &[String], when: &str| {
        let o = Out::new(saved);
        let records = o.of("XRECORD");
        let record = records.iter().find(|r| r.iter().any(|t| t.code == 320)).expect("the XRECORD");
        let now: Vec<String> = record.iter().filter(|t| t.code == 320).map(|t| t.str()).collect();
        assert_eq!(now.len(), held.len(), "{when}");
        for (now, read) in now.iter().zip(held) {
            let record = o.handle(read).map(|(kind, _)| kind);
            let want = if record.is_some() { "0" } else { read.as_str() };
            assert_eq!(now, want, "{when}: {read} is the number of {record:?}");
        }
        assert!(now.iter().any(|v| v != "0"), "{when}: values no record has the number of stay");
        now
    };
    let saved = write_dxf(&read_dxf(src.as_bytes()).expect("read"));
    let kept = check(&saved, &held, "saved");
    assert!(kept.contains(&"0".to_string()), "the save gives a record one of the numbers");
    let mut d = read_dxf(saved.as_bytes()).expect("reopen");
    let line = EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) });
    d.add(&Space::Model, Common::default(), line).expect("add");
    check(&write_dxf(&d), &kept, "saved again with one more line");
}

/// An xdata handle saved as read is one the reopened drawing never gives out: reopening a file
/// CADCraft wrote starts numbering at its own seed, below the records it numbered above it, so a
/// handle kept between the two would go to the next new object (#4177).
#[test]
fn an_xdata_handle_saved_as_read_is_not_given_to_a_new_object_after_reopening() {
    use cadcraft_doc::{Common, Space};
    use cadcraft_geom::Vec3;
    // Every handle from the source's seed up past the records the save numbers above it.
    let held: Vec<u64> = (0x100..0x600).collect();
    let xd: String = held.iter().map(|h| format!("1005 {h:X}\n")).collect();
    let src = dxf(&format!(
        "
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1018
        9 $HANDSEED
        5 100
        0 ENDSEC
        0 SECTION
        2 ENTITIES
        0 LINE
        5 2A
        100 AcDbEntity
        8 0
        100 AcDbLine
        10 0
        20 0
        30 0
        11 10
        21 0
        31 0
        1001 APP
        {xd}
        0 ENDSEC
        0 EOF
    "
    ));
    let d = read_dxf(src.as_bytes()).expect("read");
    let saved = write_dxf(&d);
    let o = Out::new(&saved);
    let kept: std::collections::HashSet<u64> =
        xdata(o.handle("2A").expect("line").1, "APP").into_iter().filter_map(|(_, v)| u64::from_str_radix(&v, 16).ok()).filter(|&h| h != 0).collect();
    let top = held.iter().copied().max().unwrap_or(0);
    let mut d = read_dxf(saved.as_bytes()).expect("reopen");
    let line = || EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) });
    while d.next_handle().0 <= top {
        let h = d.add(&Space::Model, Common::default(), line()).expect("add");
        assert!(!kept.contains(&h.0), "{:X} is saved as an xdata handle and given to a new line", h.0);
    }
}

/// An entity numbered while a file CADCraft wrote is reopened (here one whose handle another
/// block's entity has, as BSAVEAS leaves them) starts at the saved seed too, so it never takes a
/// handle the file keeps as xdata (#4177).
#[test]
fn an_entity_renumbered_on_reopening_does_not_take_a_kept_xdata_handle() {
    let src = dxf("
        0 SECTION
        2 HEADER
        9 $ACADVER
        1 AC1018
        9 $HANDSEED
        5 100
        0 ENDSEC
        0 SECTION
        2 BLOCKS
        0 BLOCK
        5 1F
        100 AcDbEntity
        8 0
        100 AcDbBlockBegin
        2 A
        70 0
        10 0
        20 0
        30 0
        3 A
        0 CIRCLE
        5 20
        100 AcDbEntity
        8 0
        100 AcDbCircle
        10 0
        20 0
        30 0
        40 1
        0 ENDBLK
        5 21
        100 AcDbEntity
        8 0
        100 AcDbBlockEnd
        0 ENDSEC
        0 SECTION
        2 ENTITIES
        0 LINE
        5 2A
        100 AcDbEntity
        8 0
        100 AcDbLine
        10 0
        20 0
        30 0
        11 10
        21 0
        31 0
        1001 APP
        1005 2B
        1005 2C
        1005 FF
        1005 100
        0 ENDSEC
        0 EOF
    ");
    let mut d = read_dxf(src.as_bytes()).expect("read");
    let mut copy = (**d.blocks.by_name("A").expect("block A")).clone();
    copy.name = "B".into();
    d.blocks.insert("B".into(), std::sync::Arc::new(copy));
    let saved = write_dxf(&d);
    let o = Out::new(&saved);
    let kept: Vec<u64> =
        xdata(o.handle("2A").expect("line").1, "APP").into_iter().filter_map(|(_, v)| u64::from_str_radix(&v, 16).ok()).filter(|&h| h != 0).collect();
    assert!(kept.contains(&0x100), "the test needs 100 kept: {kept:X?}");
    let d = read_dxf(saved.as_bytes()).expect("reopen");
    for name in ["A", "B"] {
        for e in d.blocks.by_name(name).expect("block").entities.iter() {
            assert!(!kept.contains(&e.handle.0), "block {name}'s entity took {:X}, kept as an xdata handle", e.handle.0);
        }
    }
}

#[test]
fn extension_dictionaries_on_entities_and_table_records_are_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        let check = |rec: &[Tag], key: &str, text: &str| {
            let [xd] = group(rec, "ACAD_XDICTIONARY").try_into().unwrap_or_else(|g| panic!("one extension dictionary, got {g:?}"));
            let (kind, dict) = o.handle(&xd).expect("extension dictionary");
            assert_eq!(kind, "DICTIONARY");
            assert_eq!(owner(dict), h(rec), "the extension dictionary's owner");
            let (_, x) = o.entry(dict, key).unwrap_or_else(|| panic!("{key}"));
            assert_eq!(s(x, 1), text);
        };
        check(o.handle("2A").expect("line").1, "ACME_XREC", "entity-xdict-data");
        check(o.named("LAYER", "0"), "ACME_LAYER", "layer-xdict-data");
        check(o.named("BLOCK_RECORD", "DOOR"), "ACME_BLOCK", "block-xdict-data");
    }
}

#[test]
fn image_imagedef_and_reactor_are_kept() {
    let (d, a, b) = saves(&fixture());
    let img = d.model.iter().find_map(|e| match &e.kind {
        EntityKind::Image(i) => Some(i.clone()),
        _ => None,
    });
    assert_eq!(img.map(|i| (i.path, i.name)), Some(("images/logo.png".into(), "logo".into())));
    for o in [&a, &b] {
        assert_eq!(o.of("IMAGEDEF").len(), 1);
        assert_eq!(o.of("IMAGEDEF_REACTOR").len(), 1);
        let reactor = o.of("IMAGEDEF_REACTOR")[0];
        assert_eq!(o.handle(&owner(reactor)).map(|r| r.0), Some("IMAGE"));
    }
}

#[test]
fn ucs_layer_states_and_block_descriptions_are_kept() {
    let (d, a, b) = saves(&fixture());
    let u = d.ucss.iter().find(|u| u.name == "TILTED").expect("UCS TILTED");
    assert_eq!((u.origin.x, u.origin.y, u.origin.z), (1.0, 2.0, 3.0));
    assert_eq!((u.x_axis.y, u.y_axis.x), (1.0, -1.0));
    assert_eq!(d.block("DOOR").map(|b| b.description.as_str()), Some("A door leaf"));
    let states: Vec<(&str, Vec<&str>)> =
        d.layer_states.iter().map(|s| (s.name.as_str(), s.layers.iter().map(|l| l.name.as_str()).collect())).collect();
    assert_eq!(states, [("Plan", vec!["WALLS"])]);
    for o in [&a, &b] {
        // Layer states live in the LAYER table's extension dictionary, each layer named by its
        // handle (as AutoCAD 2024 writes them; CADCraft reads and rewrites them).
        let table = o.of("TABLE").into_iter().find(|t| s(t, 2) == "LAYER").expect("LAYER table");
        let [xd] = group(table, "ACAD_XDICTIONARY").try_into().expect("LAYER table extension dictionary");
        let (_, dict) = o.handle(&xd).expect("dictionary");
        let (_, states) = o.entry(dict, "ACAD_LAYERSTATES").expect("ACAD_LAYERSTATES");
        let (_, plan) = o.entry(states, "Plan").expect("layer state Plan");
        let layers = plan.iter().skip_while(|t| t.code != 302).filter(|t| t.code == 330).map(Tag::str).collect::<Vec<_>>();
        assert_eq!((s(plan, 301), layers), ("Plan".into(), vec![h(o.named("LAYER", "WALLS"))]));
    }
}

#[test]
fn true_colours_and_colour_books_are_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        let line = o.handle("2A").expect("line").1;
        assert_eq!((s(line, 420), s(line, 430)), ("16711680".into(), "RAL$RAL 3000".into()));
        let walls = o.named("LAYER", "WALLS");
        assert_eq!((s(walls, 420), s(walls, 430)), ("13382451".into(), "RAL$RAL 3020".into()));
    }
}

#[test]
fn transparency_is_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        assert_eq!(s(o.handle("2A").expect("line").1, 440), "33554559");
    }
}

#[test]
fn hyperlinks_are_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        let url = xdata(o.handle("2A").expect("line").1, "PE_URL");
        let want: Vec<(i32, String)> =
            [(1000, "https://example.com/spec"), (1002, "{"), (1000, "Specification"), (1002, "{"), (1071, "0"), (1002, "}"), (1002, "}")]
                .iter()
                .map(|(c, v)| (*c, v.to_string()))
                .collect();
        assert_eq!(url, want);
    }
}

#[test]
fn dictionary_variables_xrecords_and_persistent_reactors_are_kept() {
    let (_, a, b) = saves(&fixture());
    for o in [&a, &b] {
        let (_, vars) = o.entry(o.root(), "AcDbVariableDictionary").expect("variable dictionary");
        let (kind, var) = o.entry(vars, "ACMEVAR").expect("ACMEVAR");
        assert_eq!((kind, s(var, 1)), ("DICTIONARYVAR", "var-value".into()));
        // The line reacts to the ACME object, and the object to its dictionary and the line.
        let line = o.handle("2A").expect("line").1;
        let reactors = group(line, "ACAD_REACTORS");
        assert!(reactors.iter().any(|r| o.handle(r).is_some_and(|x| x.0 == "ACME_OBJECT")), "line reactors {reactors:?}");
        let (_, nested) = o.entry(o.root(), "ACME_NESTED").expect("ACME_NESTED");
        let (_, obj) = o.entry(nested, "INNER").expect("INNER");
        assert_eq!(group(obj, "ACAD_REACTORS"), vec![h(nested), "2A".to_string()]);
        assert_eq!(o.handle(&s(obj, 340)).map(|r| r.0), Some("LINE"));
    }
}

#[test]
fn every_reference_names_a_written_object() {
    let (_, a, b) = saves(&fixture());
    assert_eq!(a.dangling(), Vec::<String>::new());
    assert_eq!(b.dangling(), Vec::<String>::new());
}

#[test]
fn saving_twice_writes_the_same_records() {
    let (_, a, b) = saves(&fixture());
    assert_eq!(a.counts(), b.counts());
}

/// CLASS group 91, the instance count, came with the 2004 format (DXF Reference, CLASSES). A
/// 2004+ save counts the records of every class, generated and kept; an R2000 save has none,
/// even for a kept class whose record had one (AutoCAD LT 2026 stops responding on an R2000 file
/// whose CLASS records carry a 91).
#[test]
fn class_records_have_instance_counts_from_2004_only() {
    // The fixture's ACME_OBJECT class as a 2004+ writer has it, with its count.
    let src = fixture().replacen("ACME_OBJECT\n2\nAcmeObject\n3\nAcmeApp\n90\n0\n", "ACME_OBJECT\n2\nAcmeObject\n3\nAcmeApp\n90\n0\n91\n1\n", 1);
    assert_ne!(src, fixture());
    let (d, a, b) = saves(&src);
    for out in [&a, &b] {
        for class in out.in_section("CLASSES", "CLASS") {
            let codes: Vec<i32> = class.iter().map(|t| t.code).collect();
            assert_eq!(codes, [1, 2, 3, 90, 280, 281], "R2000 CLASS {}", s(class, 1));
        }
        assert!(out.in_section("CLASSES", "CLASS").iter().any(|c| s(c, 1) == "ACME_OBJECT"));
    }
    // Binary files the same way: none at R2000, the count at 2018.
    let acme = |version: Version| {
        let bytes = write_with(&d, "x.dxf", &SaveOptions { version: Some(version), binary: true }).expect("save binary");
        let tags = craft_dxf::parse(&bytes).expect("parse binary");
        let class = sections(&tags)
            .into_iter()
            .filter(|sec| sec.name == "CLASSES")
            .flat_map(|sec| records(&sec.tags))
            .find(|(kind, class)| kind == "CLASS" && s(class, 1) == "ACME_OBJECT")
            .map(|(_, class)| class)
            .expect("ACME_OBJECT CLASS");
        let codes: Vec<i32> = class.iter().map(|t| t.code).collect();
        (codes, class.iter().find(|t| t.code == 91).map(Tag::i64))
    };
    assert_eq!(acme(Version::R2000), (vec![1, 2, 3, 90, 280, 281], None), "binary R2000 ACME_OBJECT CLASS");
    assert_eq!(acme(Version::R2018), (vec![1, 2, 3, 90, 91, 280, 281], Some(1)), "binary 2018 ACME_OBJECT CLASS");
    let r2018 = write_with(&d, "x.dxf", &SaveOptions { version: Some(Version::R2018), binary: false }).expect("save 2018");
    let out = Out::new(std::str::from_utf8(&r2018).expect("UTF-8"));
    let counts = out.counts();
    for class in out.in_section("CLASSES", "CLASS") {
        let name = s(class, 1);
        let codes: Vec<i32> = class.iter().map(|t| t.code).collect();
        assert_eq!(codes, [1, 2, 3, 90, 91, 280, 281], "2018 CLASS {name}");
        let instance_count = class.iter().find(|t| t.code == 91).map(Tag::i64);
        assert_eq!(instance_count, Some(counts.get(&name).map_or(0, |n| *n as i64)), "CLASS {name}");
    }
    assert_eq!(counts.get("ACME_OBJECT"), Some(&1));
}

#[test]
fn erased_entities_take_their_extension_data_with_them() {
    let mut d = read_dxf(fixture().as_bytes()).expect("read");
    let line = cadcraft_doc::Handle::parse_hex("2A").expect("handle");
    d.remove_entity(line).expect("erase the line");
    let o = Out::new(&write_dxf(&d));
    assert!(o.handle("2A").is_none());
    // Its extension dictionary is gone; the object that reacted to it no longer names it.
    assert!(o.of("XRECORD").iter().all(|x| s(x, 1) != "entity-xdict-data"));
    assert_eq!(o.dangling(), Vec::<String>::new());
    let (_, nested) = o.entry(o.root(), "ACME_NESTED").expect("ACME_NESTED");
    let (_, obj) = o.entry(nested, "INNER").expect("INNER");
    assert_eq!(s(obj, 340), "0", "a pointer to an erased entity becomes null");
}

#[test]
fn a_new_colour_drops_the_colour_book_name() {
    let mut d = read_dxf(fixture().as_bytes()).expect("read");
    let line = cadcraft_doc::Handle::parse_hex("2A").expect("handle");
    d.modify_entity(line, |e| e.common.color = cadcraft_color::Color::Index(3)).expect("recolour");
    if let Some(l) = d.layer_mut("WALLS") {
        l.color = cadcraft_color::Color::Index(5);
    }
    let o = Out::new(&write_dxf(&d));
    assert_eq!(s(o.handle("2A").expect("line").1, 430), "");
    assert_eq!(s(o.named("LAYER", "WALLS"), 430), "");
}

/// Hostile variants of the fixture: ownership cycles, references to nothing, oversized and
/// duplicated data. Reading and saving them never panics and writes only valid references.
#[test]
fn hostile_raw_data_never_panics() {
    let base = fixture();
    let variants: Vec<String> = vec![
        // An object that owns itself, and two that own each other.
        base.replace("5\n42\n102\n{ACAD_REACTORS\n330\n41\n", "5\n42\n102\n{ACAD_REACTORS\n330\n42\n")
            .replace("5\n2D\n330\n2B\n", "5\n2D\n330\n2D\n")
            .replace("5\n2B\n330\n2A\n", "5\n2B\n330\n2D\n"),
        // References to handles that don't exist.
        base.replace("340\n2A\n341\n11\n", "340\nFFFFF\n341\nZZ\n").replace("360\n2B\n", "360\nDEAD\n"),
        // Duplicate handles: an object with an entity's handle, an entity with an object's.
        base.replace("5\n40\n", "5\n2A\n").replace("5\n30\n", "5\n42\n"),
        // Unterminated 102 groups and stray xdata.
        base.replace("102\n}\n330\n1F\n", "330\n1F\n").replace("1001\nACME\n1000\nhello\n", "1000\nstray\n1001\n\n"),
        // Huge numbers of xdata groups and dictionary entries.
        base.replace("1000\nhello\n", &"1000\nhello\n".repeat(20_000)).replace("3\nINNER\n350\n42\n", &"3\nINNER\n350\n42\n".repeat(5_000)),
        // A handle seed below every handle, non-hex handles and absurdly large ones.
        base.replace("$HANDSEED\n5\n100\n", "$HANDSEED\n5\n1\n").replace("5\n44\n", "5\n-44\n").replace("5\n66\n", "5\nFFFFFFFFFFFFFFFF\n"),
    ];
    for (i, v) in variants.iter().enumerate() {
        assert_ne!(v, &base, "variant {i} changes the fixture");
        let Ok(d) = read_dxf(v.as_bytes()) else { continue };
        let first = write_dxf(&d);
        let o = Out::new(&first);
        assert_eq!(o.dangling(), Vec::<String>::new(), "variant {i}");
        let again = read_dxf(first.as_bytes()).expect("reopen");
        let _ = write_dxf(&again);
    }
}

/// Through the DWG bridge (acadrust): what the DWG writer and reader keep of the same data.
/// Entities and objects of custom classes, xdata on table records and blocks, entities' colour
/// book names and reactors are not kept there (acadrust gaps); the rest is.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dwg_keeps_extension_dictionaries_xrecords_and_entity_xdata() {
    cadcraft_io::dwg_worker::allow_in_process();
    let via_dwg = |d: &Drawing| cadcraft_io::read(&cadcraft_io::write(d, "x.dwg").expect("write DWG"), "x.dwg").expect("read DWG");
    let d = via_dwg(&via_dwg(&read_dxf(fixture().as_bytes()).expect("read fixture")));
    let o = Out::new(&write_dxf(&d));
    assert_eq!(o.dangling(), Vec::<String>::new());
    let line = o.handle("2A").expect("line").1;
    assert_eq!(xdata(line, "ACME").get(..2), Some(&[(1000, "hello".to_string()), (1070, "42".to_string())][..]));
    assert_eq!(xdata(line, "PE_URL").first(), Some(&(1000, "https://example.com/spec".to_string())));
    assert_eq!(s(line, 440), "33554559");
    let [xd] = group(line, "ACAD_XDICTIONARY").try_into().expect("the line's extension dictionary");
    let (_, dict) = o.handle(&xd).expect("dictionary");
    assert_eq!(o.entry(dict, "ACME_XREC").map(|x| s(x.1, 1)), Some("entity-xdict-data".into()));
    assert_eq!(o.entry(o.root(), "ACME_DATA").map(|x| s(x.1, 1)), Some("top-level-xrecord".into()));
    let (_, vars) = o.entry(o.root(), "AcDbVariableDictionary").expect("variable dictionary");
    assert_eq!(o.entry(vars, "ACMEVAR").map(|x| (x.0, s(x.1, 1))), Some(("DICTIONARYVAR", "var-value".into())));
    let table = o.of("TABLE").into_iter().find(|t| s(t, 2) == "LAYER").expect("LAYER table");
    assert_eq!(group(table, "ACAD_XDICTIONARY").len(), 1, "layer states");
    assert_eq!(s(o.named("LAYER", "WALLS"), 430), "RAL$RAL 3020");
    assert_eq!(d.block("DOOR").map(|b| b.description.as_str()), Some("A door leaf"));
    assert!(d.ucss.iter().any(|u| u.name == "TILTED"));
}

/// A linear dimension whose two extension origins are snapped to `a` and `b`, so the saved file
/// carries a DIMASSOC naming both objects.
fn add_associated_dimension(d: &mut Drawing, a: cadcraft_doc::Handle, b: cadcraft_doc::Handle) {
    use cadcraft_doc::{AssocSnap, Common, DimAssoc, DimKind, Dimension, Space};
    use cadcraft_geom::Vec3;
    let at = |point: &str, handle| DimAssoc { point: point.into(), handle, snap: AssocSnap::Mid };
    let dm = Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(5.0, -3.0, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::new(10.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: vec![at("p13", a), at("p14", b)],
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).expect("add dimension");
}

/// The handle of the one DIMASSOC object of a written file.
fn dimassoc_handle(o: &Out) -> String {
    let assocs = o.of("DIMASSOC");
    assert_eq!(assocs.len(), 1, "one DIMASSOC");
    h(assocs.first().copied().unwrap_or_default())
}

/// A source object that already has a reactor to a kept foreign object (the fixture's line 2A
/// names ACME_OBJECT 42) keeps it when a DIMASSOC reactor is added: one group with both (review on #2589).
#[test]
fn a_dimension_source_keeps_its_foreign_reactors_next_to_the_dimassoc() {
    let mut d = read_dxf(fixture().as_bytes()).expect("read fixture");
    add_associated_dimension(&mut d, cadcraft_doc::Handle(0x2A), cadcraft_doc::Handle(0x2A));
    let o = Out::new(&write_dxf(&d));
    let line = o.of("LINE").into_iter().find(|t| h(t).eq_ignore_ascii_case("2A")).expect("line 2A");
    assert_eq!(line.iter().filter(|t| t.code == 102 && t.str() == "{ACAD_REACTORS").count(), 1, "one reactor group");
    let reactors = group(line, "ACAD_REACTORS");
    assert!(reactors.contains(&dimassoc_handle(&o)), "DIMASSOC reactor: {reactors:?}");
    assert!(reactors.iter().any(|r| o.handle(r).is_some_and(|(k, _)| k == "ACME_OBJECT")), "foreign reactor kept: {reactors:?}");
    assert!(o.dangling().is_empty(), "{:?}", o.dangling());
}
/// An unmodelled entity a DIMASSOC refers to gets the reactor too, next to what it had (review on #2589).
#[test]
fn an_unknown_dimension_source_carries_the_dimassoc_reactor() {
    let mut d = read_dxf(fixture().as_bytes()).expect("read fixture");
    add_associated_dimension(&mut d, cadcraft_doc::Handle(0x30), cadcraft_doc::Handle(0x2A));
    let o = Out::new(&write_dxf(&d));
    let widget = entity_by_text(&o, "ACME_WIDGET", "widget-in-model");
    let reactors = group(widget, "ACAD_REACTORS");
    assert!(reactors.contains(&dimassoc_handle(&o)), "DIMASSOC reactor: {reactors:?}");
    assert_eq!(widget.iter().filter(|t| t.code == 102 && t.str() == "{ACAD_REACTORS").count(), 1);
    assert_eq!(owner(widget), h(o.named("BLOCK_RECORD", "*Model_Space")), "owner unchanged");
    assert!(o.dangling().is_empty(), "{:?}", o.dangling());
}

/// The handles of the `{ACAD_REACTORS` group of the record of handle `at`, after checking the
/// written text holds exactly one such group, placed as the DXF reference orders a record:
/// handle (5), then the reactors, then the owner (330), then the first subclass marker (100) and
/// any xdata (1001). Each handle appears once and names a DIMASSOC when `assoc_only` is set.
fn one_reactor_group(o: &Out, at: &str, assoc_only: bool) -> Vec<String> {
    let (_, rec) = o.handle(at).expect("source record");
    let codes: Vec<(i32, String)> = rec.iter().map(|t| (t.code, t.str())).collect();
    let starts: Vec<usize> = (0..codes.len()).filter(|&i| codes[i].0 == 102 && codes[i].1 == "{ACAD_REACTORS").collect();
    assert_eq!(starts.len(), 1, "exactly one reactor group in {codes:?}");
    let start = starts[0];
    let end = start + codes[start..].iter().position(|c| c.0 == 102 && c.1 == "}").expect("group end");
    let handles: Vec<String> = codes[start + 1..end].iter().map(|c| c.1.clone()).collect();
    assert!(codes[start + 1..end].iter().all(|c| c.0 == 330), "only 330 groups inside: {codes:?}");
    let unique: std::collections::HashSet<String> = handles.iter().map(|r| r.to_ascii_uppercase()).collect();
    assert_eq!(unique.len(), handles.len(), "each reactor once: {handles:?}");
    let pos = |code: i32| codes.iter().position(|c| c.0 == code);
    assert_eq!(pos(5), Some(0), "handle first");
    let owner_at = end + 1 + codes[end + 1..].iter().position(|c| c.0 == 330).expect("owner");
    assert!(owner_at > end, "owner after the reactors: {codes:?}");
    assert!(end < pos(100).expect("subclass marker"), "reactors before the first subclass marker");
    if let Some(x) = pos(1001) {
        assert!(end < x, "reactors before the xdata");
    }
    if assoc_only {
        for r in &handles {
            assert_eq!(o.handle(r).map(|(k, _)| k), Some("DIMASSOC"), "{r} resolves to a DIMASSOC");
        }
    }
    handles
}

/// A record that already has a reactors group (line 2A names ACME_OBJECT 42) comes out with one
/// group holding the foreign handle and the DIMASSOC, each once, in the same order after a
/// second save and with the extension dictionary group still between it and the owner.
/// Pinning test for the merge (review on #2589).
#[test]
fn a_record_with_a_reactor_group_gets_one_group_with_every_handle_once() {
    let mut d = read_dxf(fixture().as_bytes()).expect("read fixture");
    add_associated_dimension(&mut d, cadcraft_doc::Handle(0x2A), cadcraft_doc::Handle(0x2A));
    let text = write_dxf(&d);
    let o = Out::new(&text);
    let reactors = one_reactor_group(&o, "2A", false);
    assert_eq!(reactors.len(), 2, "foreign + DIMASSOC: {reactors:?}");
    let assoc = dimassoc_handle(&o);
    assert_eq!(reactors.iter().filter(|r| r.eq_ignore_ascii_case(&assoc)).count(), 1);
    assert!(reactors.iter().any(|r| o.handle(r).is_some_and(|(k, _)| k == "ACME_OBJECT")));
    let (_, line) = o.handle("2A").expect("line");
    let order: Vec<i32> = line.iter().map(|t| t.code).collect();
    let start = |name: &str| line.iter().position(|t| t.code == 102 && t.str() == format!("{{{name}"));
    let (rx, xd) = (start("ACAD_REACTORS"), start("ACAD_XDICTIONARY"));
    assert!(rx.is_some() && xd.is_some() && rx < xd, "reactors group before the extension dictionary group: {order:?}");
    assert_eq!(group(line, "ACAD_XDICTIONARY").len(), 1);
    // Our reader accepts it, the association survives, and a second save keeps the same group.
    let back = read_dxf(text.as_bytes()).expect("reopen");
    let again = Out::new(&write_dxf(&back));
    assert_eq!(again.of("DIMASSOC").len(), 1);
    let second = one_reactor_group(&again, "2A", false);
    assert_eq!(second.len(), 2, "{second:?}");
    assert!(second.iter().any(|r| again.handle(r).is_some_and(|(k, _)| k == "DIMASSOC")));
    assert!(again.dangling().is_empty(), "{:?}", again.dangling());
}

/// A record with no reactors group (line 2A with its group removed, keeping the extension
/// dictionary and the xdata) gets a new one in the preamble, between the handle and the owner,
/// so before the first subclass marker and the xdata. Pinning test (review on #2589).
#[test]
fn a_record_without_a_reactor_group_gets_a_new_one_in_the_preamble() {
    let bare = fixture().replacen("5\n2A\n102\n{ACAD_REACTORS\n330\n42\n102\n}\n", "5\n2A\n", 1);
    assert_ne!(bare, fixture(), "the fixture line lost its reactors");
    let mut d = read_dxf(bare.as_bytes()).expect("read fixture");
    add_associated_dimension(&mut d, cadcraft_doc::Handle(0x2A), cadcraft_doc::Handle(0x2A));
    let text = write_dxf(&d);
    let o = Out::new(&text);
    let (_, line) = o.handle("2A").expect("line");
    assert!(line.iter().any(|t| t.code == 1001), "the record keeps its xdata");
    let xdict_at = line.iter().position(|t| t.code == 102 && t.str() == "{ACAD_XDICTIONARY").expect("xdict group");
    let reactors = one_reactor_group(&o, "2A", true);
    assert_eq!(reactors, vec![dimassoc_handle(&o)]);
    // The preamble is the handle, then the reactors group and the extension dictionary group in
    // the DXF reference's order, then the owner: nothing else in between.
    let reactors_at = line.iter().position(|t| t.code == 102 && t.str() == "{ACAD_REACTORS").expect("reactor group");
    let owner_at = line.iter().position(|t| t.code == 330 && t.str() != reactors[0]).expect("owner");
    assert!(reactors_at < xdict_at && xdict_at < owner_at, "reactors {reactors_at}, xdict {xdict_at}, owner {owner_at}");
    assert!(line.iter().take(owner_at).all(|t| matches!(t.code, 5 | 102 | 330 | 360)), "only handle and groups before the owner");
    // Reading it back keeps the association and the DIMASSOC still resolves.
    let back = read_dxf(text.as_bytes()).expect("reopen");
    let again = Out::new(&write_dxf(&back));
    one_reactor_group(&again, "2A", true);
    assert!(again.dangling().is_empty(), "{:?}", again.dangling());
}

/// A new line used by two dimensions (so by two DIMASSOC objects) lists both, once each, in one
/// group that sits between its handle and its owner. Pinning test (review on #2589).
#[test]
fn a_source_used_by_two_associations_lists_both_dimassocs_once() {
    use cadcraft_doc::{Common, Line, Space};
    use cadcraft_geom::Vec3;
    let mut d = Drawing::new_metric();
    let line = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })).expect("add line");
    add_associated_dimension(&mut d, line, line);
    add_associated_dimension(&mut d, line, line);
    let text = write_dxf(&d);
    let o = Out::new(&text);
    let assocs: Vec<String> = o.of("DIMASSOC").into_iter().map(h).collect();
    assert_eq!(assocs.len(), 2, "one DIMASSOC per dimension");
    let reactors = one_reactor_group(&o, &line.hex(), true);
    let mut got: Vec<String> = reactors.iter().map(|r| r.to_ascii_uppercase()).collect();
    let mut want: Vec<String> = assocs.iter().map(|r| r.to_ascii_uppercase()).collect();
    got.sort();
    want.sort();
    assert_eq!(got, want, "both associations, once each");
    let back = read_dxf(text.as_bytes()).expect("reopen");
    let again = Out::new(&write_dxf(&back));
    assert_eq!(one_reactor_group(&again, &line.hex(), true).len(), 2);
    assert!(again.dangling().is_empty(), "{:?}", again.dangling());
}
