//! A DWG numbers unnamed blocks (`*U4`) anew each time it is opened: an array still finds the
//! blocks no item names.

use std::path::Path;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// An array of two items spaced 5 apart of the objects `of`.
fn array(s: &mut Session, of: &Value) -> Value {
    run(s, "arrayrect", json!({ "handles": of, "cols": 2, "rows": 1, "colSpacing": 5, "rowSpacing": 5 }))["handle"].clone()
}

/// A circle of radius `radius` replaces item `i` of array `h`.
fn replace(s: &mut Session, h: &Value, i: u32, radius: u32) {
    let c = run(s, "circle", json!({ "center": [0, 20], "radius": radius }))["handle"].clone();
    run(s, "arrayedit", json!({ "handle": h, "replace": { "handles": [c], "items": [[i, 0, 0]] } }));
}

/// What the items of array `h` show: the radius of a circle, minus the length of a line.
fn items(s: &Session, h: &Value) -> Vec<f64> {
    let d = s.doc().unwrap();
    let inside = |k: &EntityKind| {
        let EntityKind::Insert(i) = k else { panic!("not a block reference") };
        d.block(&i.block).unwrap_or_else(|| panic!("no block {}", i.block)).entities.clone()
    };
    let array = inside(&d.entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap().kind);
    let size = |k: &EntityKind| match k {
        EntityKind::Circle(c) => c.radius,
        EntityKind::Line(l) => -(l.b - l.a).len(),
        _ => 0.0,
    };
    array.iter().flat_map(|e| inside(&e.kind).iter().map(|e| size(&e.kind)).collect::<Vec<_>>()).map(f64::round).collect()
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": path.to_string_lossy() }));
    s
}

#[test]
fn an_array_keeps_its_unused_blocks_in_a_dwg_saved_twice() {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("array-dwg-source");
    let path = dir.join("array.dwg");
    let mut s = Session::new();
    let line = |s: &mut Session, length: u32| run(s, "line", json!({ "points": [[0, 0], [length, 0]] }))["handles"].clone();
    let first = line(&mut s, 1);
    let first = array(&mut s, &first);
    // Every item replaced: no item names the source.
    let source = line(&mut s, 3);
    let replaced = array(&mut s, &source);
    replace(&mut s, &replaced, 0, 4);
    replace(&mut s, &replaced, 1, 4);
    // A smaller array: no item names the circle.
    let source = line(&mut s, 5);
    let shrunk = array(&mut s, &source);
    replace(&mut s, &shrunk, 1, 6);
    run(&mut s, "arrayedit", json!({ "handle": shrunk, "cols": 1 }));
    // The blocks after these get other numbers in the DWG.
    run(&mut s, "erase", json!({ "handles": [first] }));
    run(&mut s, "purge", json!({}));
    run(&mut s, "saveas", json!({ "path": path.to_string_lossy() }));

    for time in ["first", "second"] {
        let mut s = open(&path);
        assert_eq!((items(&s, &replaced), items(&s, &shrunk)), (vec![4.0, 4.0], vec![-5.0]), "{time}");
        // Another array, so that the second save numbers the blocks differently.
        let more = line(&mut s, 7);
        array(&mut s, &more);
        run(&mut s, "qsave", json!({}));
        run(&mut s, "arrayedit", json!({ "handle": replaced, "reset": true }));
        assert_eq!(items(&s, &replaced), [-3.0, -3.0], "{time}");
        run(&mut s, "arrayedit", json!({ "handle": shrunk, "cols": 2 }));
        assert_eq!(items(&s, &shrunk), [-5.0, 6.0], "{time}");
    }
}
