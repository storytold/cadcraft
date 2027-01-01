//! RENAME during a block's REFEDIT also reaches the objects REFSET Remove took out: they are kept
//! apart from the drawing, and REFCLOSE Save writes them into the block.

use cadcraft_doc::{EntityKind, EntityStore, Unknown};
use cadcraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// How many times the objects of `es` name `name`, wherever they hold it.
fn uses(es: &EntityStore, name: &str) -> usize {
    es.iter().map(|e| format!("{e:?}").matches(&format!("\"{name}\"")).count()).sum()
}

const TABLES: [&str; 6] = ["layer", "linetype", "style", "dimstyle", "mleaderstyle", "tablestyle"];

/// A reference to block GROUPED, whose objects name an entry `OLD-<table>` of every table.
fn grouped() -> (Session, Value) {
    let mut s = Session::new();
    run(&mut s, "linetype", json!({ "load": "DASHED" }));
    run(&mut s, "rename", json!({ "table": "linetype", "from": "DASHED", "to": "OLD-linetype" }));
    s.doc_mut().unwrap().ensure_layer("OLD-layer");
    for table in ["style", "dimstyle", "mleaderstyle", "tablestyle"] {
        run(&mut s, table, json!({ "name": format!("OLD-{table}"), "current": true }));
    }
    run(&mut s, "mlstyle", json!({ "name": "WALL", "elements": [{ "offset": 0, "linetype": "OLD-linetype" }] }));
    run(&mut s, "mline", json!({ "points": [[0, 0], [50, 0]], "style": "WALL" }));
    run(&mut s, "text", json!({ "at": [0, 0], "height": 1, "text": "T" }));
    run(&mut s, "mtext", json!({ "at": [0, 5], "height": 1, "text": "M" }));
    let dim = run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] }))["handle"].clone();
    run(&mut s, "dimoverride", json!({ "handles": [dim], "DIMLTYPE": "OLD-linetype", "DIMTXSTY": "OLD-style" }));
    run(&mut s, "leader", json!({ "points": [[0, 0], [5, 5]] }));
    run(&mut s, "tolerance", json!({ "at": [0, 20], "symbol": "position", "tol1": "0.1" }));
    run(&mut s, "mleader", json!({ "points": [[0, 0], [10, 10]], "text": "N" }));
    run(&mut s, "table", json!({ "at": [0, 60], "rows": 1, "cols": 1 }));
    let line = run(&mut s, "line", json!({ "points": [[0, 0], [9, 0]] }))["handles"][0].clone();
    let line = cadcraft_doc::Handle::parse_hex(line.as_str().unwrap()).unwrap();
    let d = s.doc_mut().unwrap();
    d.modify_entity(line, |e| {
        e.common.layer = "OLD-layer".into();
        e.common.linetype = "OLD-linetype".into();
    })
    .unwrap();
    // The picture of another program's object, drawn with the line's layer and linetype.
    let graphics = vec![(**d.entity(line).unwrap()).clone()];
    let proxy = Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics };
    d.add(&cadcraft_doc::Space::Model, Default::default(), EntityKind::Unknown(proxy)).unwrap();
    let all: Vec<String> = d.model.iter().map(|e| e.handle.hex()).collect();
    run(&mut s, "-block", json!({ "name": "GROUPED", "base": [0, 0], "handles": all }));
    let insert = run(&mut s, "insert", json!({ "name": "GROUPED", "at": [0, 0] }))["handle"].clone();
    (s, insert)
}

#[test]
fn a_rename_during_refedit_reaches_the_objects_refset_removed() {
    let (mut s, insert) = grouped();
    let named = |s: &Session, prefix: &str| TABLES.map(|t| (t, uses(&s.doc().unwrap().block("GROUPED").unwrap().entities, &format!("{prefix}-{t}"))));
    let before = named(&s, "OLD");
    assert!(before.iter().all(|(_, n)| *n > 0), "{before:?}");
    let working = run(&mut s, "refedit", json!({ "handle": insert }))["working"].clone();
    run(&mut s, "refset", json!({ "remove": working }));
    for table in TABLES {
        run(&mut s, "rename", json!({ "table": table, "from": format!("OLD-{table}"), "to": format!("NEW-{table}") }));
    }
    run(&mut s, "refclose", json!({ "option": "save" }));
    assert_eq!(named(&s, "OLD"), TABLES.map(|t| (t, 0)), "the old names are gone");
    assert_eq!(named(&s, "NEW"), before, "each use has the new name");
}
