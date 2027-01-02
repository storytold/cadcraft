//! Table commands leave a table on a locked layer as it is (#5615).

use cadcraft_engine::Session;
use cadcraft_engine::doc::Handle;
use serde_json::json;

#[test]
fn table_edits_leave_a_table_on_a_locked_layer() {
    let mut s = Session::new();
    let r = s
        .execute("table", &json!({ "at": [0, 0], "cells": [["1", ""], ["2", ""], ["3", ""], ["", ""]], "rowHeight": 1.0, "colWidth": 3.0 }))
        .unwrap();
    let h = r["handle"].as_str().unwrap().to_string();
    let hd = Handle::parse_hex(&h).unwrap();
    // A merged cell, so that unmerge has something to change.
    s.execute("table.merge", &json!({ "handle": h, "row": 1, "col": 0, "rows": 1, "cols": 2 })).unwrap();
    s.execute("layer.new", &json!({ "name": "WORK" })).unwrap();
    s.execute("properties.set", &json!({ "handles": [h], "layer": "WORK" })).unwrap();
    s.execute("layer.set", &json!({ "name": "WORK", "locked": true })).unwrap();
    let before = s.doc().unwrap().entity(hd).unwrap().clone();

    for (id, mut p) in [
        ("table.set", json!({ "row": 0, "col": 0, "text": "9" })),
        ("table.insertrow", json!({})),
        ("table.insertcol", json!({})),
        ("table.deleterow", json!({ "row": 0 })),
        ("table.deletecol", json!({ "col": 1 })),
        ("table.merge", json!({ "row": 2, "col": 0, "rows": 1, "cols": 2 })),
        ("table.unmerge", json!({ "row": 1, "col": 0 })),
        ("table.break", json!({ "height": 2.0 })),
        ("table.cellstyle", json!({ "row": 0, "style": "Title" })),
        ("table.formula", json!({ "row": 3, "col": 0, "function": "sum" })),
        ("tabledit", json!({ "at": [1.0, -0.2], "text": "9" })),
        ("datalink", json!({ "remove": true })),
    ] {
        p["handle"] = json!(h);
        let e = s.execute(id, &p).map(|r| r.to_string()).expect_err(id).to_string();
        assert!(e.contains("on a locked layer"), "{id}: {e}");
        assert_eq!(s.doc().unwrap().entity(hd).unwrap(), &before, "{id}");
    }
}
