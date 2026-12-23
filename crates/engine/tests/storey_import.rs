//! STOREY.IMPORT: another office's plan becomes a storey of its own, at its own coordinates and
//! with its own layers, shown as the ghost beneath the current storey, in one undo step.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Drawing, Entity, EntityKind, HVal, Handle, Layer, Line, StoreyView};
use serde_json::json;

/// A test "file": its bytes are the $INSBASE "x,y". Model space: 30 lines on 30 layers (another
/// office's layer names), the first from 100,200 to 110,200.
fn read(bytes: &[u8], _name: &str) -> Result<Drawing, String> {
    let text = String::from_utf8_lossy(bytes);
    if text.trim() == "plain" {
        return Ok(plain_plan());
    }
    if text.trim() == "layout only" {
        return Ok(Drawing::new_metric());
    }
    if text.trim() == "field" {
        return Ok(field_plan());
    }
    if text.trim() == "other storey" {
        let mut d = plain_plan();
        d.model.modify(Handle(0x100), |e| e.common.set_storey(Some(2)));
        return Ok(d);
    }
    let (x, y) = text.trim().split_once(',').ok_or("bad test file")?;
    let (x, y): (f64, f64) = (x.parse().map_err(|_| "x")?, y.parse().map_err(|_| "y")?);
    let mut d = Drawing::new_metric();
    d.header.set("INSBASE", HVal::Point(Vec3::new(x, y, 0.0)));
    for i in 0..30u32 {
        let layer = format!("A-WALL-{i:02}-their naming");
        d.layers.push(Layer::new(&layer));
        let y = 200.0 + f64::from(i);
        let mut e = Entity::new(Handle(0x100 + i as u64), EntityKind::Line(Line { a: Vec3::new(100.0, y, 0.0), b: Vec3::new(110.0, y, 0.0) }));
        e.common.layer = layer;
        d.model.push(e);
    }
    // Their DOOR: a circle, referenced once.
    let mut door = cadcraft_engine::doc::Block::new("DOOR");
    door.entities.push(Entity::new(Handle(0x50), EntityKind::Circle(cadcraft_engine::doc::Circle { center: Vec3::ZERO, radius: 9.0 })));
    d.blocks.insert("DOOR".into(), std::sync::Arc::new(door));
    let ins = cadcraft_engine::doc::Insert {
        block: "DOOR".into(),
        insert: Vec3::new(100.0, 300.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    // A multileader showing their DOOR in place of text.
    let ml = cadcraft_engine::doc::MLeader {
        leaders: vec![vec![Vec3::new(120.0, 300.0, 0.0), Vec3::new(130.0, 310.0, 0.0)]],
        landing: Vec3::new(130.0, 310.0, 0.0),
        dogleg: 2.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: false,
        block: Some(cadcraft_engine::doc::Insert { insert: Vec3::new(132.0, 310.0, 0.0), ..ins.clone() }),
    };
    d.model.push(Entity::new(Handle(0x200), EntityKind::Insert(ins)));
    d.model.push(Entity::new(Handle(0x201), EntityKind::MLeader(ml)));
    Ok(d)
}

/// A plan drawn on layer 0: a ByBlock line, two doors whose names differ in an umlaut's case only,
/// and a dimension style with an arrowhead block of its own.
fn plain_plan() -> Drawing {
    use cadcraft_engine::doc::{Block, Circle, DimStyle};
    let mut d = Drawing::new_metric();
    let mut e = Entity::new(Handle(0x100), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(9.0, 0.0, 0.0) }));
    e.common.color = cadcraft_color::Color::ByBlock;
    d.model.push(e);
    for (i, (name, radius)) in [("T\u{dc}R", 1.0), ("T\u{fc}r", 2.0), ("TIP", 3.0), ("_ArchTick", 4.0)].into_iter().enumerate() {
        let i = i as u64;
        let mut b = Block::new(name);
        b.entities.push(Entity::new(Handle(0x50 + i), EntityKind::Circle(Circle { center: Vec3::ZERO, radius })));
        d.blocks.insert(name.into(), std::sync::Arc::new(b));
        if i < 2 {
            let insert: cadcraft_engine::doc::Insert = serde_json::from_value(json!({ "block": name, "insert": [0, 0, 0] })).unwrap();
            d.model.push(Entity::new(Handle(0x200 + i), EntityKind::Insert(insert)));
        }
    }
    let style = |name: &str, arrow: &str| DimStyle { name: name.into(), arrow_block: arrow.into(), ..Default::default() };
    d.dim_styles.extend([style("Theirs", "TIP"), style("Ticks", "_ArchTick")]);
    d
}

/// The radius of the circle block `name` holds.
fn radius(d: &Drawing, name: &str) -> f64 {
    match &d.block(name).unwrap().entities.iter().next().unwrap().kind {
        EntityKind::Circle(c) => c.radius,
        _ => 0.0,
    }
}

/// The plan file, in a folder of its own per call: the tests run at once, and one writing the
/// file while another reads it would fail the import.
fn file(base: &str) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cadcraft-storey-import-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("Bestand Nachbar.dxf");
    std::fs::write(&p, base).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn a_plan_becomes_a_ghost_storey_at_its_own_coordinates() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    let own = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let own = Handle::parse_hex(own["handles"][0].as_str().unwrap()).unwrap();
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    let undo_depth = s.state().unwrap().undo.len();
    // $INSBASE 5,5 in the file must not shift the plan.
    let r = s.execute("storey.import", &json!({ "file": file("5,5") })).unwrap();
    assert_eq!(r["storey"], "Bestand Nachbar");
    assert_eq!(r["objects"], 32);
    let d = s.doc().unwrap();
    assert_eq!(d.storeys.current_storey().unwrap().name, "EG", "still drawing on EG");
    let plan = d.storeys.by_name("Bestand Nachbar").unwrap().id;
    assert_eq!(d.ghost_storey, Some(plan));
    let imported: Vec<&Entity> = d.model.iter().filter(|e| e.common.storey() == Some(plan)).map(|e| e.as_ref()).collect();
    assert_eq!(imported.len(), 32);
    assert!(imported.iter().all(|e| d.storey_view(e) == StoreyView::Ghost));
    let EntityKind::Line(l) = &imported[0].kind else { panic!("a line") };
    assert!(l.a.xy().near(cadcraft_engine::doc::geom::Vec2::new(100.0, 200.0), 1e-9), "at the file's own coordinates: {:?}", l.a);
    assert!(d.layer("A-WALL-07-their naming").is_some(), "their layers come along");
    assert_eq!(d.entity(own).unwrap().common.storey(), d.storeys.by_name("EG").map(|x| x.id));
    // One undo step takes it all back.
    assert_eq!(s.state().unwrap().undo.len(), undo_depth + 1);
    s.undo().unwrap();
    let d = s.doc().unwrap();
    assert!(d.storeys.by_name("Bestand Nachbar").is_none());
    assert_eq!(d.model.len(), 1);
    // A file that can't be read leaves nothing behind.
    assert!(s.execute("storey.import", &json!({ "file": "/no/such/plan.dxf" })).is_err());
    assert_eq!(s.doc().unwrap().storeys.list.len(), 1);
}

#[test]
fn a_drawing_without_storeys_gets_the_plan_beneath_it() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    let own = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let own = Handle::parse_hex(own["handles"][0].as_str().unwrap()).unwrap();
    // A file that can't be read leaves the drawing without storeys.
    assert!(s.execute("storey.import", &json!({ "file": "/no/such/plan.dxf" })).is_err());
    assert!(!s.doc().unwrap().storeys.active());
    let undo_depth = s.state().unwrap().undo.len();
    let plan = file("0,0");
    s.execute("storey.import", &json!({ "file": plan })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.storeys.list.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Bestand Nachbar", "Drawing"], "bottom to top");
    assert_eq!(d.storeys.current_storey().map(|x| x.name.as_str()), Some("Drawing"));
    assert_eq!(d.storeys.home, d.storeys.current, "the drawing is number 0 and opens first");
    assert_eq!(d.entity(own).and_then(|e| e.common.storey()), Some(d.storeys.current));
    assert_eq!(d.ghost_storey, d.storeys.by_name("Bestand Nachbar").map(|x| x.id));
    assert_eq!(s.state().unwrap().undo.len(), undo_depth + 1);
    // The same file once more is a storey of its own.
    let again = s.execute("storey.import", &json!({ "file": plan })).unwrap();
    assert_eq!(again["storey"], "Bestand Nachbar 2");
    s.undo().unwrap();
    s.undo().unwrap();
    let d = s.doc().unwrap();
    assert!(!d.storeys.active());
    assert_eq!(d.model.len(), 1);
    assert!(d.is_visible(d.entity(own).unwrap()));
}

#[test]
fn a_plan_named_like_a_block_of_the_drawing_leaves_the_block_alone() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    // The drawing's own block "Bestand Nachbar" (the file's name): one circle.
    let c = s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
    let c = c.get("handle").or_else(|| c["handles"].get(0)).cloned().unwrap();
    s.execute("block", &json!({ "name": "Bestand Nachbar", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    let blocks = s.doc().unwrap().blocks.len();
    s.execute("storey.import", &json!({ "file": file("0,0") })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.block("Bestand Nachbar").unwrap().entities.len(), 1, "not redefined from the file");
    assert_eq!(d.blocks.len(), blocks + 1, "their DOOR came along, no import block left behind");
}

#[test]
fn their_door_and_ours_stay_apart() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    let c = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
    let c = c.get("handle").or_else(|| c["handles"].get(0)).cloned().unwrap();
    s.execute("block", &json!({ "name": "DOOR", "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    s.execute("storey.import", &json!({ "file": file("0,0") })).unwrap();
    let d = s.doc().unwrap();
    assert!(matches!(d.block("DOOR").unwrap().entities.iter().next().unwrap().kind, EntityKind::Line(_)), "ours unchanged");
    let theirs = d.model.iter().find_map(|e| match &e.kind {
        EntityKind::Insert(i) => Some(i.block.clone()),
        _ => None,
    });
    assert_eq!(theirs.as_deref(), Some("DOOR$IMPORT1"));
    let leader = d.model.iter().find_map(|e| match &e.kind {
        EntityKind::MLeader(m) => m.block.as_ref().map(|i| i.block.clone()),
        _ => None,
    });
    assert_eq!(leader.as_deref(), Some("DOOR$IMPORT1"), "a multileader's block follows the rename too");
    assert!(matches!(d.block("DOOR$IMPORT1").unwrap().entities.iter().next().unwrap().kind, EntityKind::Circle(_)));
}

#[test]
fn a_plan_keeps_its_own_layers_whatever_is_current() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    s.execute("layer.new", &json!({ "name": "Mine", "current": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "Mine", "locked": true })).unwrap();
    s.execute("layout.new", &json!({ "name": "Sheet" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet" })).unwrap();
    let blocks = s.doc().unwrap().blocks.len();
    let sheet = s.doc().unwrap().layouts.iter().map(|l| l.entities.len()).sum::<usize>();
    let r = s.execute("storey.import", &json!({ "file": file("plain") })).unwrap();
    assert_eq!(r["objects"], 3);
    let d = s.doc().unwrap();
    let plan = d.storeys.by_name("Bestand Nachbar").unwrap().id;
    assert_eq!(d.model.iter().filter(|e| e.common.storey() == Some(plan)).count(), 3, "in model space");
    assert_eq!(d.layouts.iter().map(|l| l.entities.len()).sum::<usize>(), sheet, "nothing on the sheet");
    assert!(d.model.iter().all(|e| e.common.layer == "0"));
    assert_eq!(d.model.iter().next().unwrap().common.color, cadcraft_color::Color::ByBlock);
    assert_eq!(d.blocks.len(), blocks + 4, "no import block left behind");
}

#[test]
fn blocks_and_arrowheads_of_a_plan_stay_theirs() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    for name in ["T\u{fc}r", "TIP", "_ArchTick"] {
        let c = s.execute("circle", &json!({ "center": [0, 0], "radius": 50 })).unwrap();
        let c = c.get("handle").or_else(|| c["handles"].get(0)).cloned().unwrap();
        s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": [c], "keep": "delete" })).unwrap();
    }
    s.execute("storey.import", &json!({ "file": file("plain") })).unwrap();
    let d = s.doc().unwrap();
    let doors: Vec<f64> = d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(radius(d, &i.block)) } else { None }).collect();
    assert_eq!(doors, [1.0, 2.0], "each reference shows its own door");
    assert!((radius(d, "T\u{fc}r") - 50.0).abs() < 1e-9, "ours unchanged");
    let arrow = |name: &str| d.dim_styles.iter().find(|t| t.name == name).unwrap().arrow_block.clone();
    assert!((radius(d, &arrow("Theirs")) - 3.0).abs() < 1e-9, "their arrowhead");
    assert_eq!(arrow("Ticks"), "_ArchTick", "a built-in arrowhead keeps its name");
}

#[test]
fn a_failed_import_keeps_the_selection() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    let own = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let own = Handle::parse_hex(own["handles"][0].as_str().unwrap()).unwrap();
    s.set_selection(vec![own]);
    assert!(s.execute("storey.import", &json!({ "file": file("not a plan") })).is_err());
    assert_eq!(s.selection(), [own]);
    assert!(!s.doc().unwrap().storeys.active());
}

/// An attribute definition with a field: its extension dictionary 0x60 owns the field 0x61.
fn field_plan() -> Drawing {
    use cadcraft_engine::doc::RawTag;
    use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let mut d = Drawing::new_metric();
    let mut s = Session::new();
    s.execute("attdef", &json!({ "tag": "NUMBER", "at": [0, 0], "height": 2, "default": "A-1" })).unwrap();
    let made = s.doc().unwrap().model.iter().next().unwrap();
    let mut e = (**made).clone();
    e.handle = Handle(0x50);
    d.model.push(e);
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.entities.insert(Handle(0x50), ForeignExtra { xdict: Some(Handle(0x60)), ..Default::default() });
    let object = |handle: u64, kind: &str, tags| ForeignObject { handle: Handle(handle), kind: kind.into(), tags };
    f.objects.push(object(0x60, "DICTIONARY", vec![tag(5, "60"), tag(330, "50"), tag(3, "ACAD_FIELD"), tag(360, "61")]));
    f.objects.push(object(0x61, "FIELD", vec![tag(5, "61"), tag(330, "60"), tag(1, "_text")]));
    d
}

#[test]
fn an_imported_attribute_definition_keeps_its_field() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    s.execute("storey.import", &json!({ "file": file("field") })).unwrap();
    let d = s.doc().unwrap();
    let def = d.model.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap();
    let root = d.foreign.entities.get(&def.handle).and_then(|x| x.xdict).expect("its extension dictionary");
    assert_eq!(d.foreign.tree(root).len(), 2, "with the field");
    let owner = d.foreign.objects.iter().find(|o| o.handle == root).and_then(|o| o.tags.iter().find(|t| t.code == 330)).unwrap();
    assert_eq!(owner.value, def.handle.hex());
}

#[test]
fn a_file_with_an_empty_model_space_is_refused() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    let e = s.execute("storey.import", &json!({ "file": file("layout only") })).unwrap_err().to_string();
    assert!(e.contains("model space is empty"), "{e}");
    assert!(!s.doc().unwrap().storeys.active(), "the drawing is as it was");
}

#[test]
fn imported_objects_are_selected_whatever_storey_their_file_had_them_on() {
    set_io(IoHooks { read, write: |_, _| Err("no writer in this test".into()), plot: None });
    let mut s = Session::new();
    for name in ["Below", "Above"] {
        s.execute("storey.new", &json!({ "name": name })).unwrap();
    }
    s.execute("storey.down", &json!({})).unwrap();
    let r = s.execute("import", &json!({ "path": file("other storey") })).unwrap();
    assert_eq!(Some(s.selection().len()), r["handles"].as_array().map(Vec::len), "{r}");
}
