//! A table has no direction of its own, so what would turn or mirror one refuses, and EXPLODE of a
//! turned block reference leaves its table in a reference (#5542).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A new drawing holding one table at (0, 10) and one line; their handles.
fn drawing() -> (Session, String, String) {
    let mut s = Session::new();
    run(&mut s, "new", json!({}));
    let t = run(&mut s, "table", json!({ "at": [0, 10], "rows": 3, "cols": 2 }))["handle"].as_str().unwrap().to_string();
    let l = run(&mut s, "line", json!({ "points": [[0, 0], [1, 0]] }))["handles"][0].as_str().unwrap().to_string();
    (s, t, l)
}

fn model(s: &Session) -> Vec<String> {
    s.doc().unwrap().model.iter().map(|e| format!("{:?} {:?}", e.handle, e.kind)).collect()
}

#[test]
fn turning_or_mirroring_a_table_is_refused_and_changes_nothing() {
    let (mut s, t, l) = drawing();
    let before = model(&s);
    let hs = json!([l, t]);
    for (id, p) in [
        ("rotate", json!({ "handles": hs, "base": [0, 0], "angle": 30 })),
        ("rotate", json!({ "handles": hs, "base": [0, 0], "angle": 180, "copy": true })),
        ("mirror", json!({ "handles": hs, "p1": [0, 0], "p2": [0, 1] })),
        ("align", json!({ "handles": hs, "s1": [0, 0], "d1": [0, 0], "s2": [1, 0], "d2": [0, 1] })),
        ("arraypolar", json!({ "handles": hs, "center": [20, 0], "count": 4, "associative": false })),
        ("grip.rotate", json!({ "handles": hs, "base": [0, 0], "angle": 45 })),
        ("mocoro", json!({ "handles": hs, "base": [0, 0], "ops": [{"move": [5, 5]}, {"rotate": 30}] })),
    ] {
        let e = s.execute(id, &p).expect_err(id).to_string();
        assert!(e.contains("table"), "{id}: {e}");
        assert_eq!(model(&s), before, "{id}");
    }
}

#[test]
fn a_table_still_moves_copies_scales_and_arrays() {
    let (mut s, t, _) = drawing();
    let hs = json!([t]);
    run(&mut s, "move", json!({ "handles": hs, "delta": [5, 0] }));
    run(&mut s, "copy", json!({ "handles": hs, "delta": [0, 20] }));
    run(&mut s, "scale", json!({ "handles": hs, "base": [0, 0], "factor": 2 }));
    run(&mut s, "rotate", json!({ "handles": hs, "base": [0, 0], "angle": 360 }));
    run(&mut s, "arraypolar", json!({ "handles": hs, "center": [50, 0], "count": 3, "rotate": false, "associative": false }));
    let tables = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Table(_))).count();
    assert_eq!(tables, 4);
}

/// The tables in model space, and in the blocks of the model's references.
fn tables_placed(s: &Session) -> (usize, usize) {
    let d = s.doc().unwrap();
    let flat = d.model.iter().filter(|e| matches!(e.kind, EntityKind::Table(_))).count();
    let held = d
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Insert(i) = &e.kind { d.block(&i.block) } else { None })
        .map(|b| b.entities.iter().filter(|e| matches!(e.kind, EntityKind::Table(_))).count())
        .sum();
    (flat, held)
}

/// Where [`tables_placed`] finds the table after EXPLODE of a reference, turned by `angle`, to a
/// block holding it and a line.
fn explode_reference(angle: f64) -> (usize, usize) {
    let (mut s, t, l) = drawing();
    run(&mut s, "block", json!({ "name": "B", "handles": [t, l], "base": [0, 0] }));
    let r = run(&mut s, "insert", json!({ "name": "B", "at": [0, 0], "rotation": angle }))["handle"].clone();
    let keep: Handle = Handle::parse_hex(r.as_str().unwrap()).unwrap();
    let other: Vec<String> = s.doc().unwrap().model.iter().filter(|e| e.handle != keep).map(|e| e.handle.hex()).collect();
    if !other.is_empty() {
        run(&mut s, "erase", json!({ "handles": other }));
    }
    run(&mut s, "explode", json!({ "handles": [r] }));
    tables_placed(&s)
}

#[test]
fn explode_of_a_turned_reference_keeps_its_table_in_a_reference() {
    assert_eq!(explode_reference(30.0), (0, 1));
}

#[test]
fn explode_of_a_level_reference_gives_its_table_as_a_table() {
    assert_eq!(explode_reference(0.0), (1, 0));
}

#[test]
fn explode_leaves_a_turned_reference_holding_only_a_table_whole() {
    let (mut s, t, _) = drawing();
    run(&mut s, "block", json!({ "name": "B", "handles": [t], "base": [0, 0] }));
    let r = run(&mut s, "insert", json!({ "name": "B", "at": [0, 0], "rotation": 30 }))["handle"].clone();
    let before = model(&s);
    let _ = s.execute("explode", &json!({ "handles": [r] }));
    assert_eq!(model(&s), before);
}

#[test]
fn explode_of_a_turned_array_keeps_its_tables_in_references() {
    let (mut s, t, _) = drawing();
    let a = run(&mut s, "arrayrect", json!({ "handles": [t], "rows": 1, "cols": 2, "colSpacing": 20, "associative": true }))["handle"].clone();
    run(&mut s, "rotate", json!({ "handles": [a], "base": [0, 0], "angle": 30 }));
    run(&mut s, "explode", json!({ "handles": [a] }));
    // Neither item's table came out level.
    assert_eq!(tables_placed(&s).0, 0);
    let d = s.doc().unwrap();
    assert!(d.model.iter().filter(|e| matches!(e.kind, EntityKind::Insert(_))).count() >= 1);
}

#[test]
fn explode_of_a_level_array_gives_its_tables_as_tables() {
    let (mut s, t, _) = drawing();
    let a = run(&mut s, "arrayrect", json!({ "handles": [t], "rows": 1, "cols": 2, "colSpacing": 20, "associative": true }))["handle"].clone();
    run(&mut s, "explode", json!({ "handles": [a] }));
    assert_eq!(tables_placed(&s), (2, 0));
}

#[test]
fn a_path_array_that_turns_a_table_is_refused_and_leaves_nothing_behind() {
    let (mut s, t, l) = drawing();
    let path = run(&mut s, "pline", json!({ "vertices": [[0, 0], [40, 0], [40, 40]] }))["handle"].clone();
    let before = model(&s);
    let p = json!({ "handles": [l, t], "path": path, "count": 5, "align": true });
    let e = s.execute("arraypath", &p).expect_err("arraypath").to_string();
    assert!(e.contains("table"), "{e}");
    assert_eq!(model(&s), before);
}

#[test]
fn a_table_on_a_locked_layer_does_not_stop_the_rest_from_turning() {
    let (mut s, t, l) = drawing();
    run(&mut s, "layer.new", json!({ "name": "Held" }));
    run(&mut s, "properties.set", json!({ "handles": [t], "layer": "Held" }));
    run(&mut s, "layer.set", json!({ "name": "Held", "locked": true }));
    let table = |s: &Session| model(s).into_iter().find(|e| e.contains("Table(")).unwrap();
    let before = (table(&s), model(&s));
    run(&mut s, "rotate", json!({ "handles": [l, t], "base": [0, 0], "angle": 30 }));
    assert_eq!(table(&s), before.0);
    assert_ne!(model(&s), before.1, "the line turned");
}

#[test]
fn explode_of_a_polar_array_keeps_its_turned_tables_in_references() {
    let (mut s, t, _) = drawing();
    let a = run(&mut s, "arraypolar", json!({ "handles": [t], "center": [40, 0], "count": 4, "associative": true }))["handle"].clone();
    run(&mut s, "explode", json!({ "handles": [a] }));
    // Only the unturned item comes out as a table; the other three stay as references.
    assert_eq!(tables_placed(&s), (1, 3));
}

/// The turned second item of a polar array takes a block named as the source, but for its case, and only
/// that block holds a table. The table stays in a reference.
#[test]
fn explode_of_a_polar_array_finds_a_table_in_a_block_that_differs_by_case() {
    let (mut s, t, l) = drawing();
    let a = run(&mut s, "arraypolar", json!({ "handles": [l], "center": [40, 0], "count": 2, "associative": true }))["handle"].clone();
    run(&mut s, "block", json!({ "name": "Tabled", "handles": [t], "base": [0, 0] }));
    let array = Handle::parse_hex(a.as_str().unwrap()).unwrap();
    let d = s.doc_mut().unwrap();
    let source = d.array_params(d.model.get(array).unwrap()).unwrap().source;
    let twin = source.to_lowercase();
    assert_ne!(twin, source);
    let mut blk = (*d.blocks.remove("Tabled").unwrap()).clone();
    blk.name.clone_from(&twin);
    d.blocks.insert(twin.clone(), blk.into());
    let EntityKind::Insert(i) = &d.model.get(array).unwrap().kind else { panic!("the array is a reference") };
    let mut items = (*d.blocks.remove(&i.block.clone()).unwrap()).clone();
    let second = items.entities.iter().nth(1).unwrap().handle;
    items.entities.modify(second, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.block.clone_from(&twin);
        }
    });
    d.blocks.insert(items.name.clone(), items.into());
    // Only the array, and not what BLOCK left of the table.
    let others: Vec<String> = d.model.iter().filter(|e| e.handle != array).map(|e| e.handle.hex()).collect();
    if !others.is_empty() {
        run(&mut s, "erase", json!({ "handles": others }));
    }
    run(&mut s, "explode", json!({ "handles": [a] }));
    assert_eq!(tables_placed(&s), (0, 1));
}
