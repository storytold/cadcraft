//! XREF Bind of a drawing with associative arrays (Bind and Insert types): the arrays can still be
//! edited, also when no object names the block ARRAYEDIT has to bring back.

use std::path::Path;
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Drawing, EntityKind, Handle};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn save(d: &Drawing, path: &Path) {
    std::fs::write(path, cadcraft_io::write(d, path).unwrap()).unwrap();
}

/// A drawing with two blocks, each holding an array of two lines. In Replaced every item became a
/// circle, so no item names the source. In Shrunk the second item became a circle and then the
/// array lost that column, so no item names the circle's block.
fn arrays() -> Drawing {
    let mut s = Session::new();
    for (name, items) in [("Replaced", vec![[0, 0, 0], [1, 0, 0]]), ("Shrunk", vec![[1, 0, 0]])] {
        let line = run(&mut s, "line", json!({ "points": [[0, 0], [1, 0]] }));
        let array = run(&mut s, "arrayrect", json!({ "handles": line["handles"], "cols": 2, "rows": 1, "colSpacing": 5, "rowSpacing": 5 }));
        let array = &array["handle"];
        let circle = run(&mut s, "circle", json!({ "center": [0, 20], "radius": 1 }));
        run(&mut s, "arrayedit", json!({ "handle": array, "replace": { "handles": [circle["handle"]], "items": items } }));
        if name == "Shrunk" {
            run(&mut s, "arrayedit", json!({ "handle": array, "cols": 1 }));
        }
        run(&mut s, "block", json!({ "name": name, "handles": [array], "base": [0, 0] }));
    }
    s.doc().unwrap().clone()
}

/// What each item of array `h` shows.
fn items(s: &Session, h: &Value) -> Vec<&'static str> {
    let d = s.doc().unwrap();
    let block = |k: &EntityKind| {
        let EntityKind::Insert(i) = k else { panic!("not a block reference") };
        d.block(&i.block).unwrap_or_else(|| panic!("no block {}", i.block)).clone()
    };
    let array = block(&d.entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap().kind);
    let shown = |b: Arc<Block>| match b.entities.iter().next().unwrap().kind {
        EntityKind::Line(_) => "line",
        EntityKind::Circle(_) => "circle",
        _ => "other",
    };
    array.entities.iter().map(|e| shown(block(&e.kind))).collect()
}

/// Reset the array in the bound copy of Replaced and grow the one in Shrunk, undoing each.
fn edit(s: &mut Session, prefix: &str) {
    for (name, change, before, after) in [
        ("Replaced", json!({ "reset": true }), vec!["circle"; 2], vec!["line"; 2]),
        ("Shrunk", json!({ "cols": 2 }), vec!["line"], vec!["line", "circle"]),
    ] {
        let r = run(s, "insert", json!({ "name": format!("{prefix}{name}"), "at": [50, 50] }));
        let r = run(s, "explode", json!({ "handles": [r["handle"]] }));
        let array = &r["handles"][0];
        assert_eq!(items(s, array), before, "{name}");
        let mut p = change;
        p["handle"] = array.clone();
        run(s, "arrayedit", p);
        assert_eq!(items(s, array), after, "{name}");
        run(s, "undo", json!({}));
        assert_eq!(items(s, array), before, "{name}: undone");
    }
}

#[test]
fn arrays_of_a_bound_xref_can_still_be_edited() {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("bind-array");
    save(&arrays(), &dir.join("site.dxf"));
    for (insert, prefix) in [(false, "site$0$"), (true, "")] {
        for ext in ["dxf", "dwg"] {
            let path = dir.join(format!("host-{insert}.{ext}"));
            save(&Drawing::new_metric(), &path);
            let open = json!({ "path": path.to_string_lossy() });
            let mut s = Session::new();
            run(&mut s, "open", open.clone());
            run(&mut s, "xattach", json!({ "path": "site.dxf" }));
            let bind = json!({ "option": "bind", "names": "site", "insert": insert });
            run(&mut s, "-xref", bind.clone());
            run(&mut s, "undo", json!({}));
            assert!(s.doc().unwrap().block("site").unwrap().xref_path.is_some(), "an xref again");
            run(&mut s, "-xref", bind);
            run(&mut s, "qsave", json!({}));
            edit(&mut s, prefix);

            let mut reopened = Session::new();
            run(&mut reopened, "open", open);
            edit(&mut reopened, prefix);
        }
    }
}
