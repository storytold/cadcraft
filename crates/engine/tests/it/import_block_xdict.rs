//! IMPORT and INSERT of a drawing file keep the extension dictionary of each block record they
//! copy (#1614): a dynamic block keeps its parameters there. The dictionary's objects come along
//! under new handles, their references to the block's own objects follow to the copies, and the
//! saved file keeps all of it. Every handle in them names this drawing's counterpart (another
//! copied block's record, a layer) or is cleared and counted, so none can name whatever this
//! drawing holds under the source's number. The library drawing is built by hand and written by
//! the real writer; the dynamic block data in it is hand-made kept data, like
//! `dynamic_block_data.rs`.

use std::collections::BTreeSet;
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject, is_handle_group};
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Block, Circle, Drawing, Entity, EntityKind, Handle, Insert, Layout, Line, RawTag, Unknown};
use serde_json::json;

use crate::temp_dir::TempDir;

fn session() -> Session {
    crate::refedit_xref::hooks();
    Session::new()
}

fn obj(handle: u64, kind: &str, tags: &[(i32, &str)]) -> ForeignObject {
    ForeignObject { handle: Handle(handle), kind: kind.into(), tags: tags.iter().map(|(c, v)| RawTag { code: *c, value: (*v).into() }).collect() }
}

fn line(handle: u64, y: f64) -> Entity {
    Entity::new(Handle(handle), EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(1.0, y, 0.0) }))
}

fn reference(handle: u64, block: &str) -> Entity {
    let insert: Insert = serde_json::from_value(json!({ "block": block, "insert": [0, 0, 0] })).unwrap();
    Entity::new(Handle(handle), EntityKind::Insert(insert))
}

/// A library drawing: block SYM (a line and a circle) is a dynamic block whose record's extension
/// dictionary holds an XRECORD "kept?" and a visibility parameter that shows the line in one state
/// and nothing in the other. The XRECORD also names `*U1`'s record and layer WALLS (340), SYM's
/// circle (480), SYM's line (xdata 1005), the model-space reference to SYM (340) and the paper
/// space's record (340, which is never copied). Anonymous block `*U1` has a dictionary with an XRECORD "anon";
/// block PLAIN has none. Model space refers to all three. The library also has a field list.
/// Handles stand for the file's own.
fn library() -> Drawing {
    let mut d = Drawing::new_metric();
    let mut sym = Block::new("SYM");
    sym.entities.push(line(0x7001, 0.0));
    sym.entities.push(Entity::new(Handle(0x7002), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
    d.blocks.insert("SYM".into(), Arc::new(sym));
    let mut anon = Block::new("*U1");
    anon.anonymous = true;
    anon.entities.push(line(0x7011, 2.0));
    d.blocks.insert("*U1".into(), Arc::new(anon));
    let mut plain = Block::new("PLAIN");
    plain.entities.push(line(0x7021, 3.0));
    d.blocks.insert("PLAIN".into(), Arc::new(plain));
    for (h, b) in [(0x7101, "SYM"), (0x7102, "*U1"), (0x7103, "PLAIN")] {
        d.model.push(reference(h, b));
    }
    d.ensure_layer("WALLS");
    d.handseed = 0x9000;
    let f = Arc::make_mut(&mut d.foreign);
    f.targets.insert(Handle(0x7E10), ("LAYER".into(), "WALLS".into()));
    f.targets.insert(Handle(0x7E20), ("NOD".into(), String::new()));
    f.dictionary.push(("ACAD_FIELDLIST".into(), Handle(0x7F20)));
    f.objects.push(obj(0x7F20, "FIELDLIST", &[(5, "7F20"), (330, "7E20"), (100, "AcDbIdSet"), (90, "0"), (100, "AcDbFieldList")]));
    f.targets.insert(Handle(0x7E00), ("BLOCK_RECORD".into(), "SYM".into()));
    f.targets.insert(Handle(0x7E01), ("BLOCK_RECORD".into(), "*U1".into()));
    f.targets.insert(Handle(0x7E30), ("BLOCK_RECORD".into(), "*PAPER_SPACE".into()));
    f.records.insert(("BLOCK_RECORD".into(), "SYM".into()), ForeignExtra { xdict: Some(Handle(0x7F00)), ..Default::default() });
    f.records.insert(("BLOCK_RECORD".into(), "*U1".into()), ForeignExtra { xdict: Some(Handle(0x7F10)), ..Default::default() });
    f.objects.push(obj(
        0x7F00,
        "DICTIONARY",
        &[(5, "7F00"), (330, "7E00"), (100, "AcDbDictionary"), (3, "OTTO_TEST"), (360, "7F01"), (3, "ACAD_ENHANCEDBLOCK"), (360, "7F02")],
    ));
    f.objects.push(obj(
        0x7F01,
        "XRECORD",
        &[
            (5, "7F01"),
            (330, "7F00"),
            (100, "AcDbXrecord"),
            (1, "kept?"),
            (340, "7E01"),
            (340, "7E10"),
            (340, "7101"),
            (340, "7E30"),
            (480, "7002"),
            (1001, "ACAD"),
            (1005, "7001"),
        ],
    ));
    f.objects.push(obj(0x7F02, "ACAD_EVALUATION_GRAPH", &[(5, "7F02"), (330, "7F00"), (100, "AcDbEvalGraph"), (91, "0"), (95, "1"), (360, "7F03")]));
    f.objects.push(obj(
        0x7F03,
        "BLOCKVISIBILITYPARAMETER",
        &[
            (5, "7F03"),
            (330, "7F02"),
            (100, "AcDbEvalExpr"),
            (90, "1"),
            (100, "AcDbBlockElement"),
            (300, "Visibility State"),
            (100, "AcDbBlockParameter"),
            (280, "1"),
            (100, "AcDbBlock1PtParameter"),
            (1010, "0"),
            (1020, "0"),
            (1030, "0"),
            (100, "AcDbBlockVisibilityParameter"),
            (301, "Visibility1"),
            (302, ""),
            (93, "1"),
            (331, "7001"),
            (92, "2"),
            (303, "On"),
            (94, "1"),
            (332, "7001"),
            (95, "0"),
            (303, "Off"),
            (94, "0"),
            (95, "0"),
        ],
    ));
    f.objects.push(obj(0x7F10, "DICTIONARY", &[(5, "7F10"), (330, "7E01"), (100, "AcDbDictionary"), (3, "OTTO_TEST"), (360, "7F11")]));
    f.objects.push(obj(0x7F11, "XRECORD", &[(5, "7F11"), (330, "7F10"), (100, "AcDbXrecord"), (1, "anon")]));
    d
}

/// The library written by the real writer to `lib.dxf` in `dir`, and the drawing read back from it
/// (the source as IMPORT and INSERT see it).
fn library_file(dir: &TempDir) -> (String, Drawing) {
    let bytes = cadcraft_io::write(&library(), "lib.dxf").unwrap();
    let path = dir.file("lib.dxf", "");
    std::fs::write(&path, &bytes).unwrap();
    let src = cadcraft_io::read(&bytes, "lib.dxf").unwrap();
    assert!(xdict(&src, "SYM").is_some() && xdict(&src, "*U1").is_some(), "the written library keeps the dictionaries");
    assert!(src.foreign.objects.iter().any(|o| o.kind == "FIELDLIST"), "the written library keeps its field list");
    let links = handles_of(&src, "SYM", "kept?");
    assert_eq!(links.iter().filter(|(_, v)| v != "0").count(), 6, "the written library keeps the XRECORD's handles: {links:?}");
    (path, src)
}

/// The handles (group, value) the XRECORD with `text` in block `block`'s dictionary holds,
/// besides its owner.
fn handles_of(d: &Drawing, block: &str, text: &str) -> Vec<(i32, String)> {
    let tree = xdict(d, block).map(|r| d.foreign.tree(r)).unwrap_or_default();
    let x = tree.iter().filter_map(|h| object(d, *h)).find(|o| o.kind == "XRECORD" && o.tags.iter().any(|t| t.code == 1 && t.value == text));
    x.map(|o| o.tags.iter().filter(|t| is_handle_group(t.code) && t.code != 330).map(|t| (t.code, t.value.trim().to_ascii_uppercase())).collect())
        .unwrap_or_default()
}

/// The object of block `block` that handle `v` names, if it is one.
fn of_block<'a>(d: &'a Drawing, block: &str, v: &str) -> Option<&'a EntityKind> {
    let h = Handle::parse_hex(v)?;
    d.block(block)?.entities.iter().find(|e| e.handle == h).map(|e| &e.kind)
}

/// SYM's XRECORD names the copies of SYM's line (1005) and circle (480), the record of the block
/// `anon` became, layer WALLS here and the copy of the model-space reference to SYM (in model space
/// after IMPORT, in the new block after INSERT), and nothing for the paper space's record.
fn assert_links(d: &Drawing, anon: &str) {
    let links = handles_of(d, "SYM", "kept?");
    let role = |v: &str| Handle::parse_hex(v).and_then(|h| d.foreign.targets.get(&h)).cloned();
    let value = |code: i32| links.iter().filter(|(c, _)| *c == code).map(|(_, v)| v.clone()).collect::<Vec<_>>();
    let xdata = value(1005);
    assert!(matches!(xdata.as_slice(), [v] if matches!(of_block(d, "SYM", v), Some(EntityKind::Line(_)))), "1005 names SYM's line: {links:?}");
    let pointer = value(480);
    assert!(matches!(pointer.as_slice(), [v] if matches!(of_block(d, "SYM", v), Some(EntityKind::Circle(_)))), "480 names SYM's circle: {links:?}");
    let soft: Vec<Option<(String, String)>> = value(340).iter().map(|v| role(v)).collect();
    assert_eq!(
        soft,
        [Some(("BLOCK_RECORD".to_string(), anon.to_ascii_uppercase())), Some(("LAYER".to_string(), "WALLS".to_string())), None, None],
        "340s: {links:?}"
    );
    let reference = value(340).get(2).and_then(|v| Handle::parse_hex(v));
    let named = d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter())).find(|e| Some(e.handle) == reference);
    assert!(named.is_some_and(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "SYM")), "the copy of the reference to SYM: {links:?}");
    assert_eq!(value(340).last().map(String::as_str), Some("0"), "the link to a record left behind is cleared");
}

fn xdict(d: &Drawing, block: &str) -> Option<Handle> {
    d.foreign.records.get(&("BLOCK_RECORD".to_string(), block.to_ascii_uppercase()))?.xdict
}

fn object(d: &Drawing, h: Handle) -> Option<&ForeignObject> {
    d.foreign.objects.iter().find(|o| o.handle == h)
}

/// Block `block` of `d`, copied from `src`'s `from`, has an extension dictionary whose tree holds
/// an XRECORD with `text`, under handles that are not the source's, and every handle in the tree
/// names an object of the tree, an object of `block`, the copy of a block reference, a record of
/// this drawing, or nothing.
fn assert_kept(d: &Drawing, src: &Drawing, block: &str, from: &str, text: &str) {
    let root = xdict(d, block).unwrap_or_else(|| panic!("{block} has an extension dictionary"));
    let tree = d.foreign.tree(root);
    let source_tree: BTreeSet<Handle> = xdict(src, from).map(|r| src.foreign.tree(r)).unwrap_or_default().into_iter().collect();
    assert_eq!(tree.len(), source_tree.len(), "{block}: the whole tree, nothing more");
    assert!(tree.iter().all(|h| !source_tree.contains(h)), "{block}: the copies have new handles");
    assert!(
        tree.iter().filter_map(|h| object(d, *h)).any(|o| o.kind == "XRECORD" && o.tags.iter().any(|t| t.code == 1 && t.value == text)),
        "{block}: the XRECORD comes along"
    );
    let own: BTreeSet<String> = d.block(block).unwrap().entities.iter().map(|e| e.handle.hex()).collect();
    let everything = d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    let references: BTreeSet<String> = everything.filter(|e| matches!(e.kind, EntityKind::Insert(_))).map(|e| e.handle.hex()).collect();
    let in_tree: BTreeSet<String> = tree.iter().map(|h| h.hex()).collect();
    let role = |v: &str| Handle::parse_hex(v).and_then(|h| d.foreign.targets.get(&h));
    let record = |v: &str| role(v).is_some_and(|k| k.0 == "BLOCK_RECORD" && k.1 == block.to_ascii_uppercase());
    for o in tree.iter().filter_map(|h| object(d, *h)) {
        for t in o.tags.iter().filter(|t| is_handle_group(t.code)) {
            let v = t.value.trim().to_ascii_uppercase();
            assert!(
                v == "0" || in_tree.contains(&v) || own.contains(&v) || references.contains(&v) || role(&v).is_some(),
                "{block}: {} {} {v} names nothing of the copy",
                o.kind,
                t.code
            );
        }
    }
    let owner = object(d, root).and_then(|o| o.tags.iter().find(|t| t.code == 330)).map(|t| t.value.clone()).unwrap_or_default();
    assert!(record(&owner), "{block}: the dictionary's owner is the block's record, not {owner}");
}

/// The handles the visibility parameter of block `block` shows in its states, and the handles of
/// `block`'s objects.
fn visibility(s: &mut Session, block: &str) -> (Vec<String>, BTreeSet<String>) {
    let m = s.execute("blocks.dynamic", &json!({ "name": block })).unwrap();
    let states = m["parameters"][0]["kind"]["states"].as_array().cloned().unwrap_or_default();
    let shown =
        states.iter().flat_map(|st| st["visible"].as_array().cloned().unwrap_or_default()).filter_map(|v| v.as_str().map(str::to_string)).collect();
    let own = s.doc().unwrap().block(block).unwrap().entities.iter().map(|e| e.handle.hex()).collect();
    (shown, own)
}

/// The dynamic block's visibility state shows the copy of the line: one object, of the block.
fn assert_dynamic(s: &mut Session, block: &str) {
    let (shown, own) = visibility(s, block);
    assert_eq!(shown.len(), 1, "{block}: the state's object survives: {shown:?}");
    assert!(shown.iter().all(|h| own.contains(h)), "{block}: the state shows the block's own copy {shown:?}, not the source's");
}

/// Save `s` to `name` in `dir` and open the file again with the real reader.
fn round_trip(s: &mut Session, dir: &TempDir, name: &str) -> Session {
    let path = dir.file(name, "");
    s.execute("saveas", &json!({ "path": path })).unwrap();
    let back = cadcraft_io::read(&std::fs::read(&path).unwrap(), name).unwrap();
    let mut r = session();
    r.open_drawing(back, name, None);
    r
}

/// A drawing that already has an anonymous block `*U1`, so the library's `*U1` is renamed, and an
/// unrelated line under the handle of the library's line in SYM: a source handle left in the copy
/// would name it.
fn target() -> Session {
    let mut s = session();
    let mut own = Block::new("*U1");
    own.anonymous = true;
    own.entities.push(line(0x30, 5.0));
    let mut d = Drawing::new_metric();
    d.blocks.insert("*U1".into(), Arc::new(own));
    d.model.push(reference(0x31, "*U1"));
    d.model.push(line(0x7001, 99.0));
    d.handseed = 0x7002;
    s.open_drawing(d, "target", None);
    s
}

/// The block the library's `*U1` became in `d`: the anonymous one that isn't `d`'s own.
fn renamed_anonymous(d: &Drawing) -> String {
    let names: Vec<&String> = d.blocks.keys().filter(|k| k.starts_with("*U") && k.as_str() != "*U1").collect();
    assert_eq!(names.len(), 1, "{names:?}");
    names[0].clone()
}

/// The checks after IMPORT or INSERT: every copied record keeps its dictionary, the target's own
/// `*U1` and the plain block get none, no handle names a source object, the library's field list
/// stays behind, and a save keeps it all.
fn check(s: &mut Session, src: &Drawing, dir: &TempDir, saved: &str) {
    let d = s.doc().unwrap().clone();
    assert_kept(&d, src, "SYM", "SYM", "kept?");
    let anon = renamed_anonymous(&d);
    assert_kept(&d, src, &anon, "*U1", "anon");
    assert_links(&d, &anon);
    assert!(!d.foreign.objects.iter().any(|o| o.kind == "FIELDLIST"), "no field list: the dictionaries hold no field");
    assert!(!d.foreign.dictionary.iter().any(|(k, _)| k == "ACAD_FIELDLIST"));
    assert!(xdict(&d, "*U1").is_none(), "the drawing's own *U1 gets nothing");
    assert!(xdict(&d, "PLAIN").is_none(), "a block without a dictionary gets none");
    assert_dynamic(s, "SYM");

    let mut r = round_trip(s, dir, saved);
    let back = r.doc().unwrap().clone();
    let anon = renamed_anonymous(&back);
    for (block, text) in [("SYM", "kept?"), (anon.as_str(), "anon")] {
        let root = xdict(&back, block).unwrap_or_else(|| panic!("{block} keeps its dictionary through a save"));
        let tree = back.foreign.tree(root);
        assert!(
            tree.iter().filter_map(|h| object(&back, *h)).any(|o| o.kind == "XRECORD" && o.tags.iter().any(|t| t.code == 1 && t.value == text)),
            "{block}: the XRECORD is saved"
        );
    }
    assert!(xdict(&back, "PLAIN").is_none());
    assert_links(&back, &anon);
    assert_dynamic(&mut r, "SYM");
}

#[test]
fn import_keeps_the_block_records_extension_dictionaries() {
    let dir = TempDir::new("import-block-xdict");
    let (path, src) = library_file(&dir);
    let mut s = target();
    let r = s.execute("import", &json!({ "path": path })).unwrap();
    assert_eq!(r["clearedReferences"], 1, "only the link to the paper space's record is cleared, and counted: {r}");
    check(&mut s, &src, &dir, "imported.dxf");
}

#[test]
fn insert_of_a_file_keeps_the_block_records_extension_dictionaries() {
    let dir = TempDir::new("insert-block-xdict");
    let (path, src) = library_file(&dir);
    let mut s = target();
    let r = s.execute("insert", &json!({ "name": "LIB", "file": path, "at": [0, 0] })).unwrap();
    // In the result, which is all an agent or script sees, as well as on the command line.
    assert_eq!(r["clearedReferences"], 1, "only the link to the paper space's record is cleared, and counted: {r}");
    assert!(s.log.iter().any(|l| l.contains("1 link ")), "the removed link is told: {:?}", s.log);
    check(&mut s, &src, &dir, "inserted.dxf");
}

/// A block picked from a library drawing keeps its own record's dictionary. What the library
/// leaves behind is cleared and counted: the model-space reference, the paper space's record, layer WALLS (only the
/// dictionary names it, so the library drops it) and the library's `*U1`, which is not copied and
/// is not the target's own `*U1`.
#[test]
fn a_block_picked_from_a_library_keeps_its_extension_dictionary() {
    let dir = TempDir::new("library-block-xdict");
    let (path, src) = library_file(&dir);
    let mut s = target();
    let r = s.execute("blocklibimport", &json!({ "path": path, "block": "SYM" })).unwrap();
    let d = s.doc().unwrap().clone();
    assert_kept(&d, &src, "SYM", "SYM", "kept?");
    let links = handles_of(&d, "SYM", "kept?");
    let value = |code: i32| links.iter().filter(|(c, _)| *c == code).map(|(_, v)| v.clone()).collect::<Vec<_>>();
    assert!(matches!(value(1005).as_slice(), [v] if matches!(of_block(&d, "SYM", v), Some(EntityKind::Line(_)))), "1005 names SYM's line: {links:?}");
    assert!(
        matches!(value(480).as_slice(), [v] if matches!(of_block(&d, "SYM", v), Some(EntityKind::Circle(_)))),
        "480 names SYM's circle: {links:?}"
    );
    assert_eq!(value(340), ["0", "0", "0", "0"], "nothing left behind is named, the target's own *U1 included");
    assert_eq!(r["clearedReferences"], 4, "the four are counted: {r}");
    assert!(xdict(&d, "*U1").is_none(), "the drawing's own *U1 gets nothing");
    assert_dynamic(&mut s, "SYM");
}

/// PURGE removes a block and leaves its kept record. A block that comes in under that name later
/// doesn't take over the old one's extension dictionary, whichever way it comes.
#[test]
fn a_block_imported_under_a_purged_blocks_name_gets_no_dictionary_of_it() {
    let dir = TempDir::new("purged-block-xdict");
    let file = |name: &str, d: &Drawing| {
        let path = dir.file(name, "");
        std::fs::write(&path, cadcraft_io::write(d, name).unwrap()).unwrap();
        path
    };
    let mut part = Drawing::new_metric();
    part.model.push(line(0x50, 7.0));
    let mut holds_sym = Drawing::new_metric();
    let mut sym = Block::new("SYM");
    sym.entities.push(line(0x50, 7.0));
    holds_sym.blocks.insert("SYM".into(), Arc::new(sym));
    holds_sym.model.push(reference(0x51, "SYM"));
    let (part, holds_sym) = (file("part.dxf", &part), file("holds-sym.dxf", &holds_sym));
    for (command, params) in [
        ("import", json!({ "path": holds_sym })),
        ("insert", json!({ "name": "PART", "file": holds_sym, "at": [0, 0] })),
        ("insert", json!({ "name": "SYM", "file": part, "at": [0, 0] })),
    ] {
        let mut s = session();
        let mut d = library();
        d.model = Default::default();
        s.open_drawing(d, "target", None);
        assert!(xdict(s.doc().unwrap(), "SYM").is_some());
        s.execute("purge", &json!({})).unwrap();
        assert!(s.doc().unwrap().block("SYM").is_none(), "SYM is purged");
        s.execute(command, &params).unwrap();
        let d = s.doc().unwrap();
        assert!(d.block("SYM").is_some(), "{command} {params} brings a SYM");
        assert!(xdict(d, "SYM").is_none(), "{command} {params}: the purged block's dictionary");
    }
}

/// A drawing with the classes `names` (numbered from 500) and a block whose record's dictionary
/// holds a proxy object, and whose objects hold a proxy entity, for each of `proxies` (its data
/// and its class number).
fn with_proxies(block: &str, names: &[&str], proxies: &[(&str, &str)]) -> Drawing {
    let mut d = Drawing::new_metric();
    let mut b = Block::new(block);
    b.entities.push(line(0x7001, 0.0));
    let mut objects = Vec::new();
    let mut root = vec![(5, "7F00".to_string()), (330, "7E00".to_string()), (100, "AcDbDictionary".to_string())];
    for (i, (data, number)) in (0u64..).zip(proxies) {
        let h = Handle(0x7F01 + i);
        root.extend([(3, format!("P{i}")), (360, h.hex())]);
        let own = [(91, *number), (95, "393245"), (70, "0"), (160, "0"), (162, "0"), (161, "16"), (310, *data), (94, "0")];
        let hex = h.hex();
        let common = [(5, hex.as_str()), (330, "7F00"), (100, "AcDbProxyObject"), (90, "499")];
        objects.push(obj(h.0, "ACAD_PROXY_OBJECT", &[&common[..], &own[..]].concat()));
        let common = [(100, "AcDbEntity"), (8, "0"), (100, "AcDbProxyEntity"), (90, "498")];
        let entity = obj(0, "", &[&common[..], &own[..]].concat());
        let entity = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: entity.tags, graphics: Vec::new() };
        b.entities.push(Entity::new(Handle(0x7100 + i), EntityKind::Unknown(entity)));
    }
    d.blocks.insert(block.into(), Arc::new(b));
    d.model.push(reference(0x7201, block));
    d.handseed = 0x9000;
    let root: Vec<(i32, &str)> = root.iter().map(|(c, v)| (*c, v.as_str())).collect();
    objects.push(obj(0x7F00, "DICTIONARY", &root));
    let f = Arc::make_mut(&mut d.foreign);
    f.targets.insert(Handle(0x7E00), ("BLOCK_RECORD".into(), block.into()));
    f.records.insert(("BLOCK_RECORD".into(), block.into()), ForeignExtra { xdict: Some(Handle(0x7F00)), ..Default::default() });
    f.objects = objects;
    f.complete_class_table = true;
    f.class_order = names.iter().map(|n| (*n).to_string()).collect();
    let class = |n: &str| obj(0, "CLASS", &[(1, n), (2, n), (3, "Test"), (90, "4095"), (91, "1"), (280, "1"), (281, "0")]).tags;
    f.classes = names.iter().map(|n| class(n)).collect();
    d
}

/// A class number is a place in the file's CLASSES: 500 is GAMMA in the inserted file and ALPHA in
/// the drawing it goes to. The copied proxies name their own classes there and in the saved file,
/// and the drawing's own proxies keep theirs (#4295). One whose number names no class there (502)
/// does not take the class added at that place.
#[test]
fn copied_proxies_keep_their_classes() {
    let dir = TempDir::new("import-proxy-class");
    let path = dir.file("parts.dxf", "");
    let parts = with_proxies("SYM", &["GAMMA", "BETA"], &[("BBBB", "500"), ("CCCC", "501")]);
    std::fs::write(&path, cadcraft_io::write(&parts, "parts.dxf").unwrap()).unwrap();
    // The class each proxy with `data` names: the object, then the entity.
    let classes = |d: &Drawing, data: &str| -> Vec<String> {
        let entities = d.blocks.values().flat_map(|b| b.entities.iter()).chain(d.model.iter()).filter_map(|e| match &e.kind {
            EntityKind::Unknown(u) => Some(&u.tags),
            _ => None,
        });
        let proxies = d.foreign.objects.iter().map(|o| &o.tags).chain(entities).filter(|t| t.iter().any(|t| t.code == 310 && t.value == data));
        proxies.map(|t| d.foreign.proxy_class(t).unwrap_or("none").to_string()).collect()
    };
    for (command, params) in [("import", json!({ "path": path })), ("insert", json!({ "name": "PARTS", "file": path, "at": [0, 0] }))] {
        for own in [true, false] {
            let mut s = session();
            let mut target = Drawing::new_metric();
            if own {
                target = with_proxies("OWN", &["ALPHA", "BETA"], &[("AAAA", "500"), ("DDDD", "502")]);
                let mut pasted = target.block("OWN").and_then(|b| b.entities.iter().last()).map(|e| (**e).clone()).unwrap();
                pasted.handle = Handle(0x7300);
                target.model.push(pasted);
            }
            s.open_drawing(target, "target", None);
            s.execute(command, &params).unwrap();
            assert_eq!(classes(s.doc().unwrap(), "DDDD"), vec!["none"; if own { 3 } else { 0 }], "{command} {own}");
            let saved = round_trip(&mut s, &dir, "saved.dxf");
            assert!(classes(saved.doc().unwrap(), "DDDD").is_empty(), "{command} {own}: saving leaves out a proxy without a class");
            for (d, when) in [(s.doc().unwrap(), "copied"), (saved.doc().unwrap(), "saved")] {
                assert_eq!(classes(d, "BBBB"), ["GAMMA", "GAMMA"], "{command} {own} {when}");
                assert_eq!(classes(d, "CCCC"), ["BETA", "BETA"], "{command} {own} {when}");
                assert_eq!(classes(d, "AAAA"), vec!["ALPHA"; if own { 2 } else { 0 }], "{command} {own} {when}");
            }
        }
    }
}

/// The class numbers of an xref's proxies are places in the CLASSES of its own file, and the host
/// can lack them. INSERT and IMPORT of a file with classes leave those numbers alone, in the xref's
/// block and in an open REFEDIT, so that REFCLOSE Save writes the proxy back (#4295).
#[test]
fn an_xrefs_proxy_stays_in_its_file_after_an_insert_or_import() {
    let dir = TempDir::new("xref-proxy-class");
    let parts = with_proxies("SYM", &["GAMMA"], &[("BBBB", "500")]);
    let parts = dir.file("parts.dxf", cadcraft_io::write(&parts, "parts.dxf").unwrap());
    let mut site = with_proxies("OWN", &["ALPHA", "BETA"], &[("AAAA", "501")]);
    let mut proxy = site.block("OWN").and_then(|b| b.entities.iter().last()).map(|e| (**e).clone()).unwrap();
    proxy.handle = Handle(0x7300);
    site.model.push(proxy);
    let site = cadcraft_io::write(&site, "site.dxf").unwrap();
    let host = dir.file("host.dxf", cadcraft_io::write(&Drawing::new_metric(), "host.dxf").unwrap());
    for (command, params) in [("import", json!({ "path": parts })), ("insert", json!({ "name": "PARTS", "file": parts, "at": [0, 0] }))] {
        for during in [false, true] {
            let file = dir.file("site.dxf", &site);
            let mut s = session();
            s.execute("open", &json!({ "path": host })).unwrap();
            let xref = s.execute("xattach", &json!({ "path": file, "at": [100, 0] })).unwrap();
            if !during {
                s.execute(command, &params).unwrap();
            }
            s.execute("refedit", &json!({ "handle": xref["handle"] })).unwrap();
            if during {
                s.execute(command, &params).unwrap();
            }
            s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
            let out = s.execute("refclose", &json!({ "option": "save" })).unwrap();
            let saved = cadcraft_io::read(&std::fs::read(&file).unwrap(), "site.dxf").unwrap();
            let classes: Vec<Option<&str>> = saved
                .model
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Unknown(u) if u.tags.iter().any(|t| t.code == 310 && t.value == "AAAA") => Some(saved.foreign.proxy_class(&u.tags)),
                    _ => None,
                })
                .collect();
            assert_eq!(classes, [Some("BETA")], "{command}, during the edit: {during}: {out}");
        }
    }
}

/// A proxy of an xref put into a block during its REFEDIT, by BLOCK or PASTEBLOCK, is still
/// numbered in the xref's file, whether INSERT or IMPORT comes after that or before. They leave it
/// alone, REFCLOSE Save writes it with its class, and the block the host keeps doesn't take a class
/// they add.
#[test]
fn an_xrefs_proxy_put_into_a_block_keeps_its_class() {
    let dir = TempDir::new("xref-proxy-in-block");
    let parts = with_proxies("SYM", &["GAMMA", "DELTA"], &[("BBBB", "501"), ("CCCC", "500")]);
    let parts = dir.file("parts.dxf", cadcraft_io::write(&parts, "parts.dxf").unwrap());
    let site = cadcraft_io::write(&with_model_proxy("OWN", &["ALPHA", "BETA"], ("AAAA", "501")), "site.dxf").unwrap();
    let plain = cadcraft_io::write(&Drawing::new_metric(), "host.dxf").unwrap();
    let (mut named, mut unnamed) = (false, false);
    let one_class = cadcraft_io::write(&with_proxies("HOSTS", &["ALPHA"], &[("DDDD", "500")]), "host.dxf").unwrap();
    for (command, params) in [("import", json!({ "path": parts })), ("insert", json!({ "name": "PARTS", "file": parts, "at": [0, 0] }))] {
        let hosts = [(&plain, false), (&plain, true), (&one_class, false), (&one_class, true)];
        for ((host, paste), first) in hosts.into_iter().flat_map(|h| [(h, false), (h, true)]) {
            let what = format!("{command} first: {first}, pasted: {paste}, host of {} bytes", host.len());
            let host = dir.file("host.dxf", host);
            let file = dir.file("site.dxf", &site);
            let mut s = session();
            s.execute("open", &json!({ "path": host })).unwrap();
            let xref = s.execute("xattach", &json!({ "path": file, "at": [100, 0] })).unwrap();
            s.execute("refedit", &json!({ "handle": xref["handle"] })).unwrap();
            let proxy = s.doc().unwrap().model.iter().find(|e| has_data(e, "AAAA")).unwrap().handle.hex();
            let class_of = |d: &Drawing, e: &Entity| -> Option<String> {
                let EntityKind::Unknown(u) = &e.kind else { return None };
                Some(d.foreign.proxy_class(&u.tags).unwrap_or("none").to_string())
            };
            // "none", or the class that is at this place in the host's own table.
            let d = s.doc().unwrap();
            let before = d.model.iter().find(|e| has_data(e, "AAAA")).and_then(|e| class_of(d, e));
            named |= before.as_deref() != Some("none");
            unnamed |= before.as_deref() == Some("none");
            if first {
                s.execute(command, &params).unwrap();
                let d = s.doc().unwrap();
                let shown = d.model.iter().find(|e| has_data(e, "AAAA")).and_then(|e| class_of(d, e));
                assert_ne!(shown.as_deref(), Some("none"), "{what}: the number names a class here now");
            }
            let block = if paste {
                s.execute("copyclip", &json!({ "handles": [proxy] })).unwrap();
                s.execute("pasteblock", &json!({ "at": [120, 0] })).unwrap();
                s.doc().unwrap().blocks.values().find(|b| b.name.starts_with("A$C")).unwrap().name.clone()
            } else {
                s.execute("block", &json!({ "name": "HELD", "base": [100, 0], "handles": [proxy], "keep": "convert" })).unwrap();
                "HELD".to_string()
            };
            let class = |d: &Drawing| -> Option<String> { class_of(d, d.block(&block)?.entities.iter().find(|e| has_data(e, "AAAA"))?) };
            if !first {
                s.execute(command, &params).unwrap();
            }
            s.execute("refclose", &json!({ "option": "save" })).unwrap();
            let saved = cadcraft_io::read(&std::fs::read(&file).unwrap(), "site.dxf").unwrap();
            assert_eq!(class(&saved).as_deref(), Some("BETA"), "{what}: in the xref's file");
            assert_eq!(class(s.doc().unwrap()), before, "{what}: in the host");
        }
    }
    assert!(named && unnamed, "both kinds of host");
}

/// A proxy that INSERT brings in can come to have every group of the xref's, handle and number
/// included, and name another class: REFCLOSE leaves it its number.
#[test]
fn a_proxy_like_the_xrefs_keeps_its_class_after_refclose() {
    let dir = TempDir::new("xref-proxy-alike");
    let host = dir.file("host.dxf", cadcraft_io::write(&with_proxies("HOSTS", &["ALPHA"], &[("DDDD", "500")]), "host.dxf").unwrap());
    let parts = dir.file("parts.dxf", cadcraft_io::write(&with_model_proxy("SYM", &["GAMMA"], ("AAAA", "500")), "parts.dxf").unwrap());
    let mut s = session();
    s.execute("open", &json!({ "path": host })).unwrap();
    // The place in the host's CLASSES that INSERT gives GAMMA, in a file where it is BETA.
    let place = s.doc().unwrap().foreign.class_order.len();
    let names: Vec<String> = (0..place).map(|i| format!("OTHER{i}")).chain(["BETA".to_string()]).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let site = with_model_proxy("OWN", &names, ("AAAA", &(500 + place).to_string()));
    let file = dir.file("site.dxf", cadcraft_io::write(&site, "site.dxf").unwrap());
    let xref = s.execute("xattach", &json!({ "path": file, "at": [100, 0] })).unwrap();
    s.execute("refedit", &json!({ "handle": xref["handle"] })).unwrap();
    s.execute("insert", &json!({ "name": "PARTS", "file": parts, "at": [0, 0] })).unwrap();
    let proxy = |d: &Drawing, e: &Entity| match &e.kind {
        EntityKind::Unknown(u) if has_data(e, "AAAA") => Some((u.tags.clone(), d.foreign.proxy_class(&u.tags).map(str::to_string))),
        _ => None,
    };
    let inserted = |d: &Drawing| d.block("PARTS").unwrap().entities.iter().find_map(|e| proxy(d, e)).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(inserted(d).0, d.model.iter().find_map(|e| proxy(d, e)).unwrap().0, "the same groups");
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert_eq!(inserted(s.doc().unwrap()).1.as_deref(), Some("GAMMA"));
}

/// The drawing `with_proxies` makes, with a copy of the block's last object in model space.
fn with_model_proxy(block: &str, names: &[&str], proxy: (&str, &str)) -> Drawing {
    let mut d = with_proxies(block, names, &[proxy]);
    let mut copy = d.block(block).and_then(|b| b.entities.iter().last()).map(|e| (**e).clone()).unwrap();
    copy.handle = Handle(0x7300);
    d.model.push(copy);
    d
}

/// Whether `e` is a proxy that holds `data`.
fn has_data(e: &Entity, data: &str) -> bool {
    matches!(&e.kind, EntityKind::Unknown(u) if u.tags.iter().any(|t| t.code == 310 && t.value == data))
}

/// The class each proxy with `data` in model space, then in the blocks, names.
fn proxy_classes(d: &Drawing, data: &str) -> Vec<String> {
    let entities = d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    let tags = entities.filter(|e| has_data(e, data)).filter_map(|e| match &e.kind {
        EntityKind::Unknown(u) => Some(&u.tags),
        _ => None,
    });
    tags.map(|t| d.foreign.proxy_class(t).unwrap_or("none").to_string()).collect()
}

/// A proxy that INSERT or IMPORT brings in while an xref is edited in place is numbered in the
/// host's CLASSES. REFCLOSE Save numbers it in the file's, in the edited objects and in the blocks
/// they use, whether the file has the class, at the same place or another, or not. The file's own
/// proxies keep their class, and one that names none doesn't take the class added.
#[test]
fn a_proxy_brought_into_an_xref_keeps_its_class() {
    let dir = TempDir::new("xref-proxy-write-back");
    let parts = dir.file("parts.dxf", cadcraft_io::write(&with_model_proxy("SYM", &["GAMMA"], ("BBBB", "500")), "parts.dxf").unwrap());
    let host = dir.file("host.dxf", cadcraft_io::write(&with_model_proxy("HOSTS", &["ALPHA", "DELTA"], ("DDDD", "501")), "host.dxf").unwrap());
    for names in [&["BETA"][..], &["GAMMA", "BETA"], &["BETA", "EPSILON", "GAMMA"]] {
        let own = 500 + names.iter().position(|n| *n == "BETA").unwrap();
        let mut site = with_model_proxy("OWN", names, ("AAAA", &own.to_string()));
        let mut dangling = site.model.iter().last().map(|e| (**e).clone()).unwrap();
        dangling.handle = Handle(0x7301);
        if let EntityKind::Unknown(u) = &mut dangling.kind {
            u.tags.iter_mut().filter(|t| t.code == 310).for_each(|t| t.value = "EEEE".into());
        }
        site.model.push(dangling.clone());
        // Also in a block the edit doesn't open.
        dangling.handle = Handle(0x7302);
        let mut spare = Block::new("SPARE");
        spare.entities.push(dangling);
        site.blocks.insert("SPARE".into(), Arc::new(spare));
        let mut site = String::from_utf8(cadcraft_io::write(&site, "site.dxf").unwrap()).unwrap();
        // Saving leaves out a proxy that names no class: its number is changed in the file.
        let classes = cadcraft_io::read(site.as_bytes(), "site.dxf").unwrap().foreign.class_order.len();
        for at in [site.rfind("EEEE").unwrap(), site.find("EEEE").unwrap()] {
            let (before, after) = site.split_at(at);
            let (before, number) = before.rsplit_once(&format!("{own}")).unwrap();
            site = [before, &(500 + classes).to_string(), number, after].concat();
        }
        let read = cadcraft_io::read(site.as_bytes(), "site.dxf").unwrap();
        assert_eq!((proxy_classes(&read, "AAAA"), proxy_classes(&read, "EEEE")), (vec!["BETA".to_string(); 2], vec!["none".to_string(); 2]));
        for (command, params) in [("import", json!({ "path": parts })), ("insert", json!({ "name": "PARTS", "file": parts, "at": [100, 0] }))] {
            let file = dir.file("site.dxf", &site);
            let mut s = session();
            s.execute("open", &json!({ "path": host })).unwrap();
            let xref = s.execute("xattach", &json!({ "path": file, "at": [100, 0] })).unwrap();
            s.execute("refedit", &json!({ "handle": xref["handle"] })).unwrap();
            s.execute(command, &params).unwrap();
            // A proxy out of a block of the file is a new object, numbered as the file's.
            let block = |e: &Entity| matches!(&e.kind, EntityKind::Insert(i) if i.block.eq_ignore_ascii_case("site|OWN"));
            let own = s.doc().unwrap().model.iter().find(|e| block(e)).unwrap().handle;
            s.execute("explode", &json!({ "handles": [own.hex()] })).unwrap();
            s.execute("refclose", &json!({ "option": "save" })).unwrap();
            let saved = cadcraft_io::read(&std::fs::read(&file).unwrap(), "site.dxf").unwrap();
            let what = format!("{command} into {names:?}");
            assert_eq!(proxy_classes(&saved, "BBBB"), ["GAMMA", "GAMMA"], "{what}");
            assert_eq!(proxy_classes(&saved, "AAAA"), ["BETA", "BETA", "BETA"], "{what}");
            assert!(proxy_classes(&saved, "EEEE").iter().all(|c| c == "none"), "{what}");
        }
    }
}

/// The xref's own file, imported while the xref is edited in place, brings the file's blocks with
/// their proxies numbered in the host's CLASSES. REFCLOSE Save takes them for the blocks the file
/// has: the same class has another number there.
#[test]
fn an_xrefs_own_file_imported_during_its_edit_is_saved_back() {
    let dir = TempDir::new("xref-own-file-import");
    let host = dir.file("host.dxf", cadcraft_io::write(&with_model_proxy("HOSTS", &["ALPHA", "DELTA"], ("DDDD", "501")), "host.dxf").unwrap());
    let file = dir.file("site.dxf", cadcraft_io::write(&with_model_proxy("OWN", &["GAMMA", "BETA"], ("AAAA", "501")), "site.dxf").unwrap());
    let mut s = session();
    s.execute("open", &json!({ "path": host })).unwrap();
    let xref = s.execute("xattach", &json!({ "path": file, "at": [100, 0] })).unwrap();
    s.execute("refedit", &json!({ "handle": xref["handle"] })).unwrap();
    s.execute("import", &json!({ "path": file })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let saved = cadcraft_io::read(&std::fs::read(&file).unwrap(), "site.dxf").unwrap();
    // The one in model space, the one imported and the one in the block.
    assert_eq!(proxy_classes(&saved, "AAAA"), ["BETA", "BETA", "BETA"]);
}

/// A block brought in during the edit is another than the file's of that name when their proxies
/// name different classes, though the numbers are the same: REFCLOSE Save refuses it.
#[test]
fn a_block_whose_proxy_has_another_class_is_not_the_xrefs() {
    let dir = TempDir::new("xref-other-class");
    let host = dir.file("host.dxf", cadcraft_io::write(&with_model_proxy("HOSTS", &["GAMMA"], ("DDDD", "500")), "host.dxf").unwrap());
    for (class, saves) in [("GAMMA", false), ("BETA", true)] {
        let file = dir.file("site.dxf", cadcraft_io::write(&with_model_proxy("OWN", &["BETA"], ("AAAA", "500")), "site.dxf").unwrap());
        let other = dir.file("other.dxf", cadcraft_io::write(&with_model_proxy("OWN", &["DELTA", class], ("AAAA", "501")), "other.dxf").unwrap());
        let mut s = session();
        s.execute("open", &json!({ "path": host })).unwrap();
        let xref = s.execute("xattach", &json!({ "path": file, "at": [100, 0] })).unwrap();
        s.execute("refedit", &json!({ "handle": xref["handle"] })).unwrap();
        s.execute("import", &json!({ "path": other })).unwrap();
        let out = s.execute("refclose", &json!({ "option": "save" }));
        assert_eq!(out.is_ok(), saves, "{class}: {out:?}");
        if let Err(e) = out {
            assert!(e.to_string().contains("a different block of that name"), "{e}");
        }
    }
}

/// A layout added from a template brings the classes of its proxies: a proxy of the drawing whose
/// number names no class doesn't take one of them.
#[test]
fn a_proxy_without_a_class_takes_none_from_a_template() {
    let mut office = with_model_proxy("SYM", &["GAMMA"], ("BBBB", "500"));
    let shown: Vec<Entity> = office.model.iter().map(|e| (**e).clone()).collect();
    let mut sheet = Layout::new("Sheet", 1);
    for (h, mut e) in (0x7400u64..).zip(shown) {
        e.handle = Handle(h);
        sheet.entities.push(e);
    }
    office.layouts = vec![sheet].into();
    let dir = TempDir::new("template-proxy-class");
    let path = dir.file("office.dxf", cadcraft_io::write(&office, "office.dxf").unwrap());
    let mut s = session();
    s.open_drawing(with_model_proxy("OWN", &["ALPHA"], ("DDDD", "501")), "target", None);
    s.execute("layout.template", &json!({ "path": path, "layouts": ["Sheet"] })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(proxy_classes(d, "DDDD"), ["none", "none"]);
    let on_sheet = d.layouts.iter().flat_map(|l| l.entities.iter()).filter(|e| has_data(e, "BBBB"));
    let classes: Vec<_> = on_sheet.filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { d.foreign.proxy_class(&u.tags) } else { None }).collect();
    assert_eq!(classes, ["GAMMA"]);
    assert_eq!(proxy_classes(d, "BBBB"), ["GAMMA"]);
}

/// A proxy of the drawing whose number names no class is outside the working set: INSERT and IMPORT
/// of a file with classes go through during REFEDIT, and it doesn't take the class they add.
#[test]
fn a_proxy_without_a_class_does_not_stop_an_import_during_refedit() {
    let dir = TempDir::new("refedit-dangling-proxy");
    let parts = dir.file("parts.dxf", cadcraft_io::write(&with_proxies("SYM", &["GAMMA"], &[("BBBB", "500")]), "parts.dxf").unwrap());
    for (command, params) in [("import", json!({ "path": parts })), ("insert", json!({ "name": "PARTS", "file": parts, "at": [0, 0] }))] {
        let mut s = session();
        s.open_drawing(with_model_proxy("OWN", &["ALPHA"], ("DDDD", "501")), "target", None);
        s.execute("refedit", &json!({ "handle": "7201" })).unwrap();
        s.execute(command, &params).unwrap();
        s.execute("refclose", &json!({ "option": "save" })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(proxy_classes(d, "DDDD"), ["none", "none"], "{command}");
        assert!(proxy_classes(d, "BBBB").iter().all(|c| c == "GAMMA"), "{command}");
        assert!(!proxy_classes(d, "BBBB").is_empty(), "{command}");
    }
}
