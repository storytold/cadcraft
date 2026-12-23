//! Storeys and other files: an xref edited in place keeps its own storeys, and a plan imported as a
//! storey brings what it refers to.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::set_image_decoder;
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_engine::doc::geom::{Vec2, Vec3};
use cadcraft_engine::doc::{Block, Circle, Drawing, Entity, EntityKind, Handle, Image, Line, RawTag, Storey, XrefStatus};
use serde_json::{Value, json};

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(tag: &str) -> Folder {
    crate::refedit_xref::hooks();
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("storey-files").join(format!("{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

fn save(d: &Drawing, path: &Path) -> String {
    std::fs::write(path, cadcraft_io::write(d, path).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

fn line(d: &mut Drawing, y: f64, storey: Option<u32>) -> Handle {
    let h = d.new_handle();
    let mut e = Entity::new(h, EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) }));
    e.common.set_storey(storey);
    d.model.push(e);
    h
}

fn insert(d: &mut Drawing, block: &str) {
    let i: cadcraft_engine::doc::Insert = serde_json::from_value(json!({ "block": block, "insert": [0, 0, 0] })).unwrap();
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::Insert(i)));
}

#[test]
fn an_xref_edited_in_place_keeps_its_own_storeys() {
    let dir = folder("refclose");
    let mut house = Drawing::new_metric();
    house.storeys.list = vec![Storey { id: 1, name: "EG".into() }, Storey { id: 2, name: "OG".into() }];
    house.storeys.current = 1;
    let (ground, upper) = (line(&mut house, 0.0, Some(1)), line(&mut house, 5.0, Some(2)));
    let file = dir.0.join("house.dxf");
    save(&house, &file);
    let host = save(&Drawing::new_metric(), &dir.0.join("host.dxf"));
    let mut s = Session::new();
    s.execute("open", &json!({ "path": host })).unwrap();
    s.execute("storey.new", &json!({ "name": "Site" })).unwrap();
    let r = s.execute("xattach", &json!({ "path": "house.dxf", "at": [0, 0] })).unwrap();
    s.execute("refedit", &json!({ "handle": r["handle"] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 9], [10, 9]] })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let back = cadcraft_io::read(&std::fs::read(&file).unwrap(), &file).unwrap();
    assert_eq!(back.storeys.list.len(), 2);
    assert_eq!(back.model.len(), 3, "the edit is saved");
    let storey = |h: Handle| back.entity(h).and_then(|e| e.common.storey());
    assert_eq!((storey(ground), storey(upper)), (Some(1), Some(2)));
    let new = back.model.iter().find(|e| ![ground, upper].contains(&e.handle)).unwrap();
    assert_eq!(new.common.storey(), None, "a storey of the host means nothing in the file");
}

/// A plan in `dir`/plan with an image and an xref beside it, and one of each that is missing.
fn plan(dir: &Path) -> String {
    let dir = dir.join("plan");
    std::fs::create_dir_all(&dir).unwrap();
    let mut site = Drawing::new_metric();
    line(&mut site, 1.0, None);
    save(&site, &dir.join("site.dxf"));
    let pixels = cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap();
    std::fs::write(dir.join("scan.png"), cadcraft_io::raster::encode_png(&pixels).unwrap()).unwrap();
    let mut d = Drawing::new_metric();
    for path in ["scan.png", "gone.png"] {
        let h = d.new_handle();
        let image = Image {
            path: path.into(),
            name: path.trim_end_matches(".png").into(),
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(2.0, 1.0),
            ..Image::default()
        };
        d.model.push(Entity::new(h, EntityKind::Image(image)));
    }
    for (name, path) in [("site", "site.dxf"), ("lost", "lost.dxf")] {
        let mut b = Block::new(name);
        b.xref_path = Some(path.into());
        d.blocks.insert(name.into(), Arc::new(b));
        insert(&mut d, name);
    }
    save(&d, &dir.join("plan.dxf"))
}

fn warnings(r: &Value) -> Vec<String> {
    r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

#[test]
fn an_imported_plan_shows_its_images_and_xrefs_and_says_what_is_missing() {
    let dir = folder("references");
    let plan = plan(&dir.0);
    let mut s = Session::new();
    let r = s.execute("storey.import", &json!({ "file": plan })).unwrap();
    let d = s.doc().unwrap();
    let images: Vec<&Image> = d.model.iter().filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i) } else { None }).collect();
    assert_eq!(images.len(), 2);
    assert!(d.rasters.get(&images[0].path).is_some(), "{} is loaded", images[0].path);
    assert!(images.iter().all(|i| Path::new(&i.path).is_absolute()), "found from this drawing's folder too");
    let site = d.block("site").unwrap();
    assert_eq!((site.xref_status, site.entities.len()), (XrefStatus::Loaded, 1));
    let said = warnings(&r);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().any(|m| m.contains("gone.png")) && said.iter().any(|m| m.contains("lost")), "{said:?}");
}

#[test]
fn an_import_of_a_cut_off_file_says_so() {
    let dir = folder("cut");
    let mut d = Drawing::new_metric();
    line(&mut d, 0.0, None);
    let file = dir.0.join("plan.dxf");
    save(&d, &file);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.trim_end().trim_end_matches("EOF").trim_end().trim_end_matches('0')).unwrap();
    let mut s = Session::new();
    let r = s.execute("storey.import", &json!({ "file": file.to_string_lossy() })).unwrap();
    assert!(warnings(&r).iter().any(|m| m.contains("EOF")), "{r}");
}

#[test]
fn a_plan_using_the_import_blocks_name_and_links_of_its_own_comes_in_whole() {
    let dir = folder("names");
    let mut d = Drawing::new_metric();
    let mut b = Block::new("STOREYIMPORT$1");
    let h = d.new_handle();
    b.entities.push(Entity::new(h, EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 3.0 })));
    d.blocks.insert("STOREYIMPORT$1".into(), Arc::new(b));
    insert(&mut d, "STOREYIMPORT$1");
    // Drawn in CADCraft, so the dimension is tied to its line.
    let mut p = Session::new();
    p.open_drawing(d, "plan", None);
    let l = p.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    p.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let own: Vec<usize> = assoc(p.doc().unwrap()).iter().map(Vec::len).collect();
    let file = save(p.doc().unwrap(), &dir.0.join("plan.dxf"));
    let read = cadcraft_io::read(&std::fs::read(&file).unwrap(), &file).unwrap();
    assert_eq!(assoc(&read).iter().map(Vec::len).collect::<Vec<_>>(), own, "{l}");
    let mut s = Session::new();
    // Handles of this drawing that the file uses for other objects.
    for y in 0..40 {
        s.execute("line", &json!({ "points": [[0, y], [1, y]] })).unwrap();
    }
    s.execute("storey.import", &json!({ "file": file })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.block("STOREYIMPORT$1").map(|b| b.entities.len()), Some(1), "the plan's block, and no other left");
    let ghost = d.ghost_storey;
    let links = assoc(d);
    assert_eq!(links.iter().map(Vec::len).collect::<Vec<_>>(), own);
    for h in links.concat() {
        let e = d.entity(h).unwrap();
        assert!(matches!(e.kind, EntityKind::Line(_)) && e.common.storey() == ghost, "the dimension follows the plan's line");
    }
}

#[test]
fn a_block_renamed_on_import_keeps_its_records_links_and_a_name_that_fits() {
    let dir = folder("renamed");
    let long = "D".repeat(250);
    let mut plan = Drawing::new_metric();
    for name in ["DOOR", &long] {
        let mut b = Block::new(name);
        let h = plan.new_handle();
        b.entities.push(Entity::new(h, EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 3.0 })));
        plan.blocks.insert(name.into(), Arc::new(b));
        insert(&mut plan, name);
    }
    plan.handseed = 0x9000;
    // DOOR's record has a dictionary with an XRECORD that names the end of the block, and a line of
    // the plan.
    let wall = line(&mut plan, 4.0, None).hex();
    let obj = |h: u64, kind: &str, tags: &[(i32, &str)]| ForeignObject {
        handle: Handle(h),
        kind: kind.into(),
        tags: tags.iter().map(|(c, v)| RawTag { code: *c, value: (*v).into() }).collect(),
    };
    let f = Arc::make_mut(&mut plan.foreign);
    f.targets.insert(Handle(0x7E00), ("BLOCK_RECORD".into(), "DOOR".into()));
    f.targets.insert(Handle(0x7E01), ("ENDBLK".into(), "DOOR".into()));
    f.records.insert(("BLOCK_RECORD".into(), "DOOR".into()), ForeignExtra { xdict: Some(Handle(0x7F00)), ..Default::default() });
    f.objects.push(obj(0x7F00, "DICTIONARY", &[(5, "7F00"), (330, "7E00"), (100, "AcDbDictionary"), (3, "ENDS"), (360, "7F01")]));
    f.objects.push(obj(0x7F01, "XRECORD", &[(5, "7F01"), (330, "7F00"), (100, "AcDbXrecord"), (280, "1"), (340, "7E01"), (330, &wall)]));
    let file = save(&plan, &dir.0.join("plan.dxf"));
    let mut own = Drawing::new_metric();
    for name in ["DOOR", &long] {
        own.blocks.insert(name.into(), Arc::new(Block::new(name)));
    }
    let mut s = Session::new();
    s.open_drawing(own, "own", None);
    s.execute("storey.import", &json!({ "file": file })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.blocks.keys().all(|k| k.len() <= 255), "{:?}", d.blocks.keys().map(String::len).collect::<Vec<_>>());
    assert_eq!(d.blocks.keys().filter(|k| k.contains("$IMPORT")).count(), 2);
    let record = d.foreign.objects.iter().find(|o| o.kind == "XRECORD").expect("the dictionary came along");
    let link = record.tags.iter().find(|t| t.code == 340).and_then(|t| Handle::parse_hex(&t.value)).unwrap();
    assert_eq!(d.foreign.targets.get(&link), Some(&("ENDBLK".to_string(), "DOOR$IMPORT1".to_string())), "the plan's DOOR, not this drawing's");
    let link = record.tags.iter().rev().find(|t| t.code == 330).and_then(|t| Handle::parse_hex(&t.value)).unwrap();
    assert!(d.model.get(link).is_some_and(|e| matches!(e.kind, EntityKind::Line(_))), "the plan's line in this drawing");
}

/// The objects each dimension of model space is tied to.
fn assoc(d: &Drawing) -> Vec<Vec<Handle>> {
    d.model
        .iter()
        .filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm.assoc.iter().map(|a| a.handle).collect()) } else { None })
        .collect()
}

#[test]
fn what_an_imported_plan_lacks_is_not_taken_from_beside_this_drawing() {
    let dir = folder("beside");
    let own_path = dir.0.join("own.dxf");
    let mut own = Drawing::new_metric();
    line(&mut own, 1.0, None);
    save(&own, &own_path);
    save(&own, &dir.0.join("lost.dxf"));
    let pixels = cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap();
    std::fs::write(dir.0.join("gone.png"), cadcraft_io::raster::encode_png(&pixels).unwrap()).unwrap();
    let plan = plan(&dir.0);
    let mut s = Session::new();
    s.open_drawing(own, "own", Some(own_path.to_string_lossy().into_owned()));
    let r = s.execute("storey.import", &json!({ "file": plan })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.block("site").unwrap().xref_status, XrefStatus::Loaded);
    let lost = d.block("lost").unwrap();
    assert_ne!(lost.xref_status, XrefStatus::Loaded);
    assert!(lost.entities.is_empty(), "another file of that name is not the plan's");
    let said = warnings(&r);
    assert!(said.iter().any(|m| m.contains("gone.png")) && said.iter().any(|m| m.contains("lost")), "{said:?}");
}

#[test]
fn an_imported_plan_that_refers_to_this_drawing_is_circular() {
    let dir = folder("circular");
    let own_path = dir.0.join("own.dxf");
    let mut own = Drawing::new_metric();
    line(&mut own, 1.0, None);
    save(&own, &own_path);
    let mut plan = Drawing::new_metric();
    let mut b = Block::new("own");
    b.xref_path = Some("own.dxf".into());
    plan.blocks.insert("own".into(), Arc::new(b));
    insert(&mut plan, "own");
    let file = save(&plan, &dir.0.join("plan.dxf"));
    let mut s = Session::new();
    s.open_drawing(own, "own", Some(own_path.to_string_lossy().into_owned()));
    let r = s.execute("storey.import", &json!({ "file": file })).unwrap();
    assert!(warnings(&r).iter().any(|m| m.contains("circular")), "{r}");
}

#[test]
fn files_an_imported_plan_names_are_the_ones_beside_the_plan() {
    let dir = folder("named");
    let png = |at: &Path, w: u32| {
        let pixels = cadcraft_engine::doc::Raster::new(w, 1, vec![255; 4 * w as usize]).unwrap();
        std::fs::write(at, cadcraft_io::raster::encode_png(&pixels).unwrap()).unwrap();
    };
    let scan = |d: &mut Drawing| {
        let h = d.new_handle();
        let image = Image { path: "scan.png".into(), name: "scan".into(), size: Vec2::new(2.0, 1.0), ..Image::default() };
        d.model.push(Entity::new(h, EntityKind::Image(image)));
    };
    // The plan's xref shows an image, and a table of the plan is filled from a file.
    let there = dir.0.join("plan");
    std::fs::create_dir_all(&there).unwrap();
    png(&there.join("scan.png"), 3);
    let mut site = Drawing::new_metric();
    scan(&mut site);
    save(&site, &there.join("site.dxf"));
    let mut maker = Session::new();
    maker.execute("table", &json!({ "at": [0, 0], "rows": 2, "cols": 2 })).unwrap();
    let mut plan = maker.doc().unwrap().clone();
    let table = plan.model.last().unwrap().handle;
    plan.model.modify(table, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            t.data_link = Some(cadcraft_engine::doc::DataLink { path: "rooms.csv".into(), start_row: 0 });
        }
    });
    let mut b = Block::new("site");
    b.xref_path = Some("site.dxf".into());
    plan.blocks.insert("site".into(), Arc::new(b));
    insert(&mut plan, "site");
    let file = save(&plan, &there.join("plan.dxf"));
    // This drawing has files of the same names.
    png(&dir.0.join("scan.png"), 7);
    std::fs::write(dir.0.join("rooms.csv"), "mine,1\n").unwrap();
    let own_path = dir.0.join("own.dxf");
    let mut own = Drawing::new_metric();
    scan(&mut own);
    save(&own, &own_path);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": own_path.to_string_lossy() })).unwrap();
    let r = s.execute("storey.import", &json!({ "file": file })).unwrap();
    assert!(warnings(&r).is_empty(), "{r}");
    let d = s.doc().unwrap();
    let widths = |d: &Drawing, st: &cadcraft_engine::doc::EntityStore| -> Vec<Option<u32>> {
        st.iter().filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(d.rasters.get(&i.path).map(|r| r.width())) } else { None }).collect()
    };
    assert_eq!(widths(d, &d.block("site").unwrap().entities), [Some(3)], "the plan's image");
    assert_eq!(widths(d, &d.model), [Some(7)], "this drawing's image");
    let r = s.execute("datalinkupdate", &json!({})).unwrap();
    assert_eq!(r["updated"], 0, "{r}");
}

#[test]
fn long_block_names_that_start_alike_all_get_a_name_of_their_own() {
    let dir = folder("alike");
    // More than 10,000, each different only in what a number appended to it cuts off.
    let names: Vec<String> = (0..10_050).map(|i| format!("{}{i:06}", "D".repeat(249))).collect();
    let with_blocks = || {
        let mut d = Drawing::new_metric();
        for name in &names {
            d.blocks.insert(name.clone(), Arc::new(Block::new(name)));
        }
        d
    };
    let mut plan = with_blocks();
    insert(&mut plan, &names[10_049]);
    let file = save(&plan, &dir.0.join("plan.dxf"));
    let mut s = Session::new();
    s.open_drawing(with_blocks(), "own", None);
    s.execute("storey.import", &json!({ "file": file })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.blocks.keys().filter(|k| k.contains("$IMPORT")).count(), names.len());
    let Some(EntityKind::Insert(i)) = d.model.last().map(|e| &e.kind) else { panic!("the plan's insert") };
    assert!(i.block.contains("$IMPORT"), "the plan's block, not this drawing's: {}", i.block);
}
