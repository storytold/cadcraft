//! BLOCK redefinition: no self-referencing blocks, names are case-insensitive (#250).

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use serde_json::{Value, json};

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> String {
    s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

/// Kinds of the entities in block `name`, as "line"/"insert:<block>".
fn contents(s: &Session, name: &str) -> Vec<String> {
    let b = s.doc().unwrap().block(name).unwrap().clone();
    b.entities
        .iter()
        .map(|e| match &e.kind {
            EntityKind::Insert(i) => format!("insert:{}", i.block),
            EntityKind::Line(_) => "line".to_string(),
            _ => "other".to_string(),
        })
        .collect()
}

#[test]
fn a_block_cannot_be_redefined_to_reference_itself() {
    let mut s = Session::new();
    // Command line: -BLOCK redefines B (Yes) from the reference BLOCK converted plus a new line.
    s.script("LINE 0,0 10,0\n\nBLOCK B 0,0 L\n\nLINE 0,0 0,10\n\n-BLOCK B Y 0,0 ALL\n\n").unwrap();
    assert!(s.running.is_none());
    assert!(s.log.iter().any(|l| l.contains("references itself")), "{:?}", s.log);
    assert_eq!(contents(&s, "B"), ["line"], "B keeps its original definition");
    assert_eq!(s.doc().unwrap().model.len(), 2, "the reference and the new line stay in the drawing");

    // Through a nested block: A holds B's reference, B holds A's.
    let mut s = Session::new();
    let l = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let a = s.execute("block", &json!({ "name": "A", "base": [0, 0], "handles": [l] })).unwrap()["insert"].clone();
    let l = line(&mut s, [0.0, 0.0], [0.0, 10.0]);
    let b = s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [a, l] })).unwrap()["insert"].clone();
    let r = s.execute("block", &json!({ "name": "a", "base": [0, 0], "handles": [b] }));
    assert!(r.is_err_and(|e| e.to_string().contains("references itself")));
    assert_eq!(contents(&s, "A"), ["line"]);

    // Through a multileader whose content is the block being redefined.
    let m = s.execute("mleader", &json!({ "points": [[0, 0], [10, 5]], "block": "A" })).unwrap()["handle"].clone();
    let r = s.execute("block", &json!({ "name": "A", "base": [0, 0], "handles": [m] }));
    assert!(r.is_err_and(|e| e.to_string().contains("references itself")));
    assert_eq!(contents(&s, "A"), ["line"]);
}

#[test]
fn redefining_with_a_different_case_replaces_the_block() {
    let mut s = Session::new();
    let l = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [l] })).unwrap();
    let l = line(&mut s, [0.0, 0.0], [0.0, 10.0]);
    s.execute("block", &json!({ "name": "DOOR", "base": [0, 0], "handles": [l], "keep": "delete" })).unwrap();
    let list = s.execute("blocks.list", &json!({})).unwrap();
    let names: Vec<&str> = list["blocks"].as_array().unwrap().iter().filter_map(|b| b["name"].as_str()).collect();
    assert_eq!(names, ["Door"]);
    assert_eq!(s.doc().unwrap().blocks.values().map(|b| b.entities.len()).collect::<Vec<_>>(), [1]);
    let v: Vec<Value> = s.doc().unwrap().block("Door").unwrap().entities.iter().map(|e| serde_json::to_value(&e.kind).unwrap()).collect();
    assert_eq!(v[0]["b"]["y"], json!(10.0), "the new definition replaced the old one");
}

#[test]
fn block_guards_xref_bedit_locked_layers_and_viewports() {
    // 1. Refuse redefining an attached xref block.
    let mut s = Session::new();
    let mut xref = cadcraft_doc::Block::new("X");
    xref.xref_path = Some("child.dxf".into());
    s.doc_mut().unwrap().blocks.insert("X".into(), std::sync::Arc::new(xref));
    let l = line(&mut s, [0.0, 0.0], [1.0, 1.0]);
    assert!(s.execute("block", &json!({ "name": "X", "base": [0, 0], "handles": [l] })).is_err());
    assert!(s.doc().unwrap().block("X").unwrap().xref_path.is_some());

    // 2. Refuse redefining the block open in BEDIT.
    let mut s = Session::new();
    let l = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [l] })).unwrap();
    s.execute("bedit", &json!({ "name": "B" })).unwrap();
    let l2 = line(&mut s, [0.0, 5.0], [10.0, 5.0]);
    assert!(s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [l2] })).is_err());
    s.execute("bclose", &json!({ "save": true })).unwrap();

    // 3. Refuse convert/delete when any selected object is on a locked layer; retain still copies.
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "LOCKED" })).unwrap();
    let l = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let u = line(&mut s, [0.0, 2.0], [10.0, 2.0]);
    s.execute("properties.set", &json!({ "handles": [l], "layer": "LOCKED" })).unwrap();
    s.execute("layer.set", &json!({ "name": "LOCKED", "locked": true })).unwrap();
    for keep in ["convert", "delete"] {
        for hs in [json!([l]), json!([u, l])] {
            let err = s.execute("block", &json!({ "name": "BLK_LOCK", "base": [0, 0], "handles": hs, "keep": keep })).unwrap_err();
            assert!(err.to_string().contains("locked"), "{err}");
            assert!(s.doc().unwrap().block("BLK_LOCK").is_none());
        }
    }
    assert_eq!(s.doc().unwrap().model.len(), 2);
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_)) && e.common.layer == "LOCKED"));
    s.execute("block", &json!({ "name": "BLK_LOCK_RETAIN", "base": [0, 0], "handles": [l], "keep": "retain" })).unwrap();
    assert_eq!(s.doc().unwrap().block("BLK_LOCK_RETAIN").unwrap().entities.len(), 1);
    assert_eq!(s.doc().unwrap().model.len(), 2);

    // 4. Refuse viewports and entities from another space.
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [10, 10], "p2": [100, 100] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    assert!(s.execute("block", &json!({ "name": "VP_LOCAL", "base": [0, 0], "handles": [vp] })).is_err());
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    assert!(s.execute("block", &json!({ "name": "HAS_VP", "base": [0, 0], "handles": [vp] })).is_err());
    assert!(s.doc().unwrap().block("HAS_VP").is_none());
}

#[test]
fn mixed_block_selection_cannot_replace_a_definition() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    s.execute("block", &json!({ "name": "Mix", "handles": [a], "keep": "retain" })).unwrap();
    let original = s.doc().unwrap().blocks["Mix"].clone();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let b = line(&mut s, [2.0, 0.0], [3.0, 0.0]);
    let vp = s.execute("mview", &json!({ "p1": [10, 10], "p2": [50, 50] })).unwrap()["viewports"][0].clone();
    for invalid in [json!(a), vp, json!("FFFFFFFF")] {
        assert!(s.execute("block", &json!({ "name": "Mix", "handles": [b, invalid], "keep": "convert" })).is_err());
        assert!(std::sync::Arc::ptr_eq(&original, &s.doc().unwrap().blocks["Mix"]));
    }
}

#[test]
fn block_prompts_leave_out_erased_objects_and_those_of_another_space() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("mview", &json!({ "p1": [10, 10], "p2": [100, 100] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    line(&mut s, [0.0, 5.0], [1.0, 5.0]);
    s.set_selection(vec![]);
    let sheets = s.doc().unwrap().layouts.clone();
    // The set holds both lines and the layout's viewport; one line is erased before BLOCK.
    s.cmdline("(progn (setq ss (ssget \"X\")) (entdel (entlast)) (command \"_.-BLOCK\" \"N\" \"0,0\" ss \"\"))").unwrap();
    assert_eq!(contents(&s, "N"), ["line"]);
    assert!(s.doc().unwrap().model.is_empty());
    assert_eq!(s.doc().unwrap().layouts, sheets, "the layout keeps its viewport");
}

#[test]
fn block_keeps_spaces_distinct_from_the_open_definition() {
    let mut s = Session::new();
    let first = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    s.execute("block", &json!({ "name": "B", "handles": [first] })).unwrap();
    s.execute("bedit", &json!({ "name": "B" })).unwrap();
    let second = line(&mut s, [0.0, 0.0], [0.0, 1.0]);
    s.execute("block", &json!({ "name": " B ", "handles": [second] })).unwrap();
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert_eq!(contents(&s, " B "), ["line"]);
    assert_eq!(contents(&s, "B"), ["line", "insert: B "]);
}
