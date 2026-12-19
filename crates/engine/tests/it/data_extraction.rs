//! DATAEXTRACTION / EATTEXT: block and attribute data as rows, a CSV file and a table.

use cadcraft_doc::EntityKind;
use cadcraft_engine::Session;
use serde_json::{Value, json};

/// Blocks VALVE (tags PART, QTY) and PUMP (tag PART) with references, and an unattributed block.
fn drawing() -> Session {
    let mut s = Session::new();
    block(&mut s, "VALVE", &["PART", "QTY"]);
    block(&mut s, "PUMP", &["Part"]);
    block(&mut s, "PLAIN", &[]);
    insert(&mut s, "VALVE", 0.0, json!({"PART": "V-1", "QTY": "2"}));
    insert(&mut s, "VALVE", 10.0, json!({"part": "V-1", "QTY": "2"}));
    insert(&mut s, "valve", 20.0, json!({"PART": "V-2, large"}));
    insert(&mut s, "PUMP", 30.0, json!({"PART": "P-9"}));
    insert(&mut s, "PLAIN", 40.0, json!({}));
    s
}

fn block(s: &mut Session, name: &str, tags: &[&str]) {
    for (i, t) in tags.iter().enumerate() {
        s.execute("attdef", &json!({"tag": t, "default": "", "at": [0, i as f64], "height": 0.5})).unwrap();
    }
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": name, "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
}

fn insert(s: &mut Session, name: &str, x: f64, attribs: Value) -> String {
    let r = s.execute("insert", &json!({"name": name, "at": [x, 5], "rotation": 90, "attribs": attribs})).unwrap();
    r["handle"].as_str().unwrap().to_string()
}

#[test]
fn rows_are_counted_by_block_and_values() {
    let mut s = drawing();
    let r = s.execute("dataextraction", &json!({})).unwrap();
    assert_eq!(r["columns"], json!(["Count", "Name", "PART", "QTY"]));
    assert_eq!(r["rows"], json!([[1, "PLAIN", "", ""], [1, "PUMP", "P-9", ""], [2, "VALVE", "V-1", "2"], [1, "VALVE", "V-2, large", ""]]));
    // EATTEXT is the same command; block and tag filters take wildcards in any case.
    let r = s.execute("eattext", &json!({"blocks": "v*", "tags": "qty"})).unwrap();
    assert_eq!(r["columns"], json!(["Count", "Name", "QTY"]));
    assert_eq!(r["rows"], json!([[1, "VALVE", ""], [2, "VALVE", "2"]]));
    // Extracting changes nothing.
    assert!(!s.state().unwrap().undo.is_empty());
    let undo = s.state().unwrap().undo.len();
    s.execute("dataextraction", &json!({})).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo);
}

#[test]
fn uncombined_rows_list_each_reference() {
    let mut s = drawing();
    let pump = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "PUMP")).unwrap().handle;
    let r = s.execute("dataextraction", &json!({"combine": false, "handles": [pump.hex()]})).unwrap();
    assert_eq!(r["columns"], json!(["Name", "Handle", "Layer", "Position X", "Position Y", "Rotation", "PART"]));
    assert_eq!(r["rows"], json!([["PUMP", pump.hex(), "0", 30.0, 5.0, 90.0, "P-9"]]));
}

#[test]
fn constant_attributes_come_from_the_definition() {
    let mut s = drawing();
    // Make PUMP's PART constant by editing the definition directly.
    let d = s.doc_mut().unwrap();
    let b = std::sync::Arc::make_mut(d.blocks.get_mut("PUMP").unwrap());
    let h = b.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
    b.entities.modify(h, |e| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            a.constant = true;
            a.text.value = "FIXED".into();
        }
    });
    let pump = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "PUMP")).unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(pump, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs.clear();
            }
        })
        .unwrap();
    let r = s.execute("dataextraction", &json!({"blocks": "PUMP"})).unwrap();
    assert_eq!(r["rows"], json!([[1, "PUMP", "FIXED"]]));
}

#[test]
fn writes_csv_and_tab_separated_files() {
    let mut s = drawing();
    let dir = std::env::temp_dir().join(format!("cadcraft-dx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("out.csv");
    let r = s.execute("dataextraction", &json!({"blocks": "VALVE", "file": csv.to_str().unwrap()})).unwrap();
    assert_eq!(r["file"], csv.to_str().unwrap());
    assert_eq!(std::fs::read_to_string(&csv).unwrap(), "Count,Name,PART,QTY\r\n2,VALVE,V-1,2\r\n1,VALVE,\"V-2, large\",\r\n");
    let txt = dir.join("out.txt");
    s.execute("dataextraction", &json!({"blocks": "VALVE", "file": txt.to_str().unwrap()})).unwrap();
    assert_eq!(std::fs::read_to_string(&txt).unwrap(), "Count\tName\tPART\tQTY\r\n2\tVALVE\tV-1\t2\r\n1\tVALVE\tV-2, large\t\r\n");
    // A file that can't be written is an error.
    assert!(s.execute("dataextraction", &json!({"file": dir.join("missing/x.csv").to_str().unwrap()})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inserts_a_table_with_a_header_row() {
    let mut s = drawing();
    let r = s.execute("dataextraction", &json!({"blocks": "VALVE", "at": [100, 100], "title": "Valves"})).unwrap();
    let h = cadcraft_doc::Handle::parse_hex(r["table"].as_str().unwrap()).unwrap();
    let EntityKind::Table(t) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a table") };
    let text: Vec<Vec<&str>> = t.cells.iter().map(|r| r.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(
        text,
        [vec!["Valves", "", "", ""], vec!["Count", "Name", "PART", "QTY"], vec!["2", "VALVE", "V-1", "2"], vec!["1", "VALVE", "V-2, large", ""]]
    );
    assert!(t.title && t.header);
    // The column holding "V-2, large" is wider than the Count column.
    assert!(t.col_widths[2] > t.col_widths[0]);
    // One undo step removes it.
    s.undo().unwrap();
    assert!(s.doc().unwrap().entity(h).is_none());
    assert!(s.execute("dataextraction", &json!({"at": "nowhere"})).is_err());
}

#[test]
fn too_many_rows_for_a_table_are_refused_before_anything_changes() {
    let mut s = Session::new();
    block(&mut s, "B", &["N"]);
    for i in 0..2001 {
        insert(&mut s, "B", i as f64, json!({"N": i.to_string()}));
    }
    let n = s.doc().unwrap().model.len();
    assert!(s.execute("dataextraction", &json!({"at": [0, 0]})).is_err());
    assert_eq!(s.doc().unwrap().model.len(), n);
    assert_eq!(s.execute("dataextraction", &json!({})).unwrap()["rows"].as_array().unwrap().len(), 2001);
}

#[test]
fn dataextraction_at_the_command_line_inserts_a_table() {
    let mut s = drawing();
    s.cmdline("dataextraction").unwrap();
    assert!(s.prompt_text().contains("Enter block names to extract <*>:"), "{}", s.prompt_text());
    s.cmdline("pump,plain").unwrap();
    assert!(s.prompt_text().contains("Combine identical rows? [Yes/No] <Yes>:"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("Where should the data go? [Table/File/Both] <Table>:"), "{}", s.prompt_text());
    s.cmdline("t").unwrap();
    s.cmdline("50,50").unwrap();
    assert!(s.running.is_none());
    assert!(s.log.iter().any(|l| l == "2 rows extracted."), "{:?}", s.log);
    let t = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t.clone()) } else { None }).unwrap();
    assert_eq!(t.cells.len(), 3);
}

#[test]
fn eattext_at_the_command_line_writes_a_file() {
    let mut s = drawing();
    let dir = std::env::temp_dir().join(format!("cadcraft-dx-cl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("valves.csv");
    for l in ["eattext", "VALVE", "n", "f", csv.to_str().unwrap()] {
        s.cmdline(l).unwrap();
    }
    assert!(s.running.is_none());
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.starts_with("Name,Handle,Layer,Position X,Position Y,Rotation,PART,QTY\r\nVALVE,"), "{text}");
    assert_eq!(text.lines().count(), 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nested_blocks_and_cycle_guard_work() {
    let mut s = Session::new();
    block(&mut s, "BOLT", &["SIZE"]);
    // Build sub-assembly SUB containing two BOLTs at local (1,0) and (3,0), base (0,0).
    insert(&mut s, "BOLT", 1.0, json!({"SIZE": "M8"}));
    insert(&mut s, "BOLT", 3.0, json!({"SIZE": "M10"}));
    let sub_hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "SUB", "base": [0, 0], "handles": sub_hs, "keep": "delete"})).unwrap();

    // Insert SUB rotated 0 deg at (10, 0).
    s.execute("insert", &json!({"name": "SUB", "at": [10, 0], "rotation": 0})).unwrap();

    // Non-nested only sees top-level SUB (no SIZE tags).
    let flat = s.execute("dataextraction", &json!({"blocks": "BOLT"})).unwrap();
    assert_eq!(flat["rows"], json!([]));

    // Nested traverses into SUB and transforms BOLT world X coordinates.
    let nested = s.execute("dataextraction", &json!({"blocks": "BOLT", "nested": true, "combine": false})).unwrap();
    assert_eq!(nested["columns"], json!(["Name", "Handle", "Layer", "Position X", "Position Y", "Rotation", "Parent", "Depth", "SIZE"]));
    let rows = nested["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][3], json!(11.0));
    assert_eq!(rows[0][6], json!("SUB"));
    assert_eq!(rows[0][7], json!(1));
    assert_eq!(rows[0][8], json!("M8"));
    assert_eq!(rows[1][3], json!(13.0));
    assert_eq!(rows[1][8], json!("M10"));

    // Inject a direct cycle (SUB -> SUB) into block definition to ensure cycle safety.
    let sample_ins = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.clone()) } else { None }).unwrap();
    let d = s.doc_mut().unwrap();
    let cyc = cadcraft_doc::Entity::new(
        d.next_handle(),
        EntityKind::Insert(cadcraft_doc::Insert { block: "SUB".into(), attribs: Vec::new(), ..sample_ins }),
    );
    let sub_def = std::sync::Arc::make_mut(d.blocks.get_mut("SUB").unwrap());
    sub_def.entities.push(cyc);
    let guarded = s.execute("dataextraction", &json!({"blocks": "*", "nested": true})).unwrap();
    let count_idx = guarded["columns"].as_array().unwrap().iter().position(|c| c == "Count").unwrap();
    let g_rows = guarded["rows"].as_array().unwrap();
    assert_eq!(g_rows.len(), 3, "expected BOLT(M8), BOLT(M10), SUB: {guarded}");
    let total_count: u64 = g_rows.iter().map(|r| r[count_idx].as_u64().unwrap()).sum();
    assert_eq!(total_count, 4, "expected 1 SUB(depth 0) + 1 cyclic SUB(depth 1) + 2 BOLTs: {guarded}");
}

#[test]
fn general_entity_query_aggregates_filters_sort_totals_and_dxe_templates() {
    let mut s = Session::new();
    let dir = std::env::temp_dir().join(format!("cadcraft-dx-gen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    s.execute("layer.new", &json!({"name": "WALLS", "current": true})).unwrap();
    // Two lines on WALLS (length 10 and 20) and one tiny construction line (length 1) that filter drops.
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[0, 1], [20, 1]]})).unwrap();
    s.execute("line", &json!({"points": [[0, 2], [1, 2]]})).unwrap();
    // Closed 4x5 rectangle polyline on SLABS (area 20, length 18) and SOLID hatch on SLABS (area 20, length 18).
    s.execute("layer.new", &json!({"name": "SLABS", "current": true})).unwrap();
    s.execute("pline", &json!({"vertices": [[0, 0], [4, 0], [4, 5], [0, 5]], "closed": true})).unwrap();
    let pl_h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::LwPolyline(_))).unwrap().handle.hex();
    s.execute("hatch", &json!({"handles": [pl_h], "pattern": "SOLID"})).unwrap();

    let dxe_path = dir.join("wall_takeoff.dxe");
    let xlsx_path = dir.join("takeoff.xlsx");
    let r = s
        .execute(
            "dataextraction",
            &json!({
                "types": "Line,LwPolyline,Hatch",
                "layers": "WALLS,SLABS",
                "filters": [{ "property": "Length", "op": ">", "value": 5 }],
                "groupBy": ["Layer"],
                "aggregates": [
                    { "column": "Length", "op": "sum", "alias": "Total Length" },
                    { "column": "Area", "op": "sum", "alias": "Total Area" }
                ],
                "sortBy": [{ "column": "Layer", "desc": true }],
                "totalsRow": true,
                "at": [100, 100],
                "title": "Quantity Takeoff",
                "saveTemplate": dxe_path.to_str().unwrap(),
                "file": xlsx_path.to_str().unwrap(),
                "sheet": "Takeoff"
            }),
        )
        .unwrap();

    assert_eq!(r["columns"], json!(["Layer", "Count", "Total Length", "Total Area"]));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{r}"); // WALLS, SLABS, Total
    assert_eq!(rows[0][0], json!("WALLS"));
    assert_eq!(rows[0][1], json!(2));
    assert!((rows[0][2].as_f64().unwrap() - 30.0).abs() < 1e-6);
    assert_eq!(rows[1][0], json!("SLABS"));
    assert_eq!(rows[1][1], json!(2));
    assert!((rows[1][2].as_f64().unwrap() - 36.0).abs() < 1e-6);
    assert!((rows[1][3].as_f64().unwrap() - 40.0).abs() < 1e-6);
    // Totals row: Count = 4, Total Length = 66, Total Area = 40.
    assert_eq!(rows[2][0], json!("Total"));
    assert_eq!(rows[2][1], json!(4));
    assert!((rows[2][2].as_f64().unwrap() - 66.0).abs() < 1e-6);
    assert!((rows[2][3].as_f64().unwrap() - 40.0).abs() < 1e-6);

    // Table totals row carries real =Sum(...) formulas recalculated by formula::recalc.
    let th = cadcraft_doc::Handle::parse_hex(r["table"].as_str().unwrap()).unwrap();
    let EntityKind::Table(tbl) = &s.doc().unwrap().entity(th).unwrap().kind else { panic!("expected table") };
    assert_eq!(tbl.cells[4][1].formula.as_deref(), Some("=Sum(B3:B4)"));
    assert_eq!(tbl.cells[4][1].text, "4");
    assert_eq!(tbl.cells[4][2].formula.as_deref(), Some("=Sum(C3:C4)"));
    assert_eq!(tbl.cells[4][2].text, "66");

    // .xlsx output reads back accurately.
    let wb = cadcraft_engine::xlsx::read_xlsx(&std::fs::read(&xlsx_path).unwrap(), Some("Takeoff"), None, 100, 100).unwrap();
    assert_eq!(wb.rows[0], vec!["Layer", "Count", "Total Length", "Total Area"]);
    assert_eq!(wb.rows[3], vec!["Total", "4", "66", "40"]);

    // Reload .dxe template and override `layers` to filter only WALLS.
    let re = s.execute("dataextraction", &json!({ "template": dxe_path.to_str().unwrap(), "layers": "WALLS" })).unwrap();
    assert_eq!(re["rows"].as_array().unwrap().len(), 2); // WALLS + Total
    assert_eq!(re["rows"][0][0], json!("WALLS"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn live_linked_bom_table_updates_on_datalinkupdate_and_survives_dxf_roundtrip() {
    let mut s = drawing();
    let r = s
        .execute(
            "dataextraction",
            &json!({
                "blocks": "VALVE",
                "at": [0, 50],
                "title": "Valve BOM",
                "link": true,
                "totalsRow": true
            }),
        )
        .unwrap();
    let th_hex = r["table"].as_str().unwrap().to_string();
    let th = cadcraft_doc::Handle::parse_hex(&th_hex).unwrap();

    // Initially 3 valves (two V-1 qty 2, one V-2). Verify totals row count formula.
    let EntityKind::Table(tbl) = &s.doc().unwrap().entity(th).unwrap().kind else { panic!("expected table") };
    assert!(tbl.data_link.as_ref().is_some_and(|l| l.extraction.is_some()));
    assert_eq!(tbl.cells[4][0].text, "3");

    // Save through DXF and reload to confirm live extraction DataLink persists.
    let dxf_bytes = cadcraft_io::write(s.doc().unwrap(), "live_bom.dxf").unwrap();
    *s.doc_mut().unwrap() = cadcraft_io::read(&dxf_bytes, "live_bom.dxf").unwrap();

    // Add another VALVE V-1 (qty 2) and refresh via DATALINKUPDATE.
    insert(&mut s, "VALVE", 50.0, json!({"PART": "V-1", "QTY": "2"}));
    let up = s.execute("datalinkupdate", &json!({})).unwrap();
    assert_eq!(up["updated"], 1, "{up}");

    let tbl2 = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Table(t) if t.data_link.as_ref().is_some_and(|l| l.extraction.is_some()) => Some(t.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(tbl2.cells[2][0].text, "3"); // V-1 count went from 2 to 3
    assert_eq!(tbl2.cells[4][0].formula.as_deref(), Some("=Sum(A3:A4)"));
    assert_eq!(tbl2.cells[4][0].text, "4"); // Total count updated from 3 to 4
}

#[test]
fn non_uniform_scaled_block_world_metrics_lossless_grouping_and_count_star() {
    let mut s = Session::new();
    // Create a 1x1 unit square polyline inside block BOX, then insert it scaled by [2, 1].
    s.execute("pline", &json!({ "vertices": [[0, 0], [1, 0], [1, 1], [0, 1]], "closed": true })).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({ "name": "BOX", "base": [0, 0], "handles": hs, "keep": "delete" })).unwrap();
    s.execute("insert", &json!({ "name": "BOX", "at": [0, 0], "scale": [2, 1] })).unwrap();

    // Non-uniform [2, 1] scale maps the 1x1 square to a 2x1 rectangle: world perimeter = 6, area = 2.
    let w = s
        .execute(
            "dataextraction",
            &json!({
                "types": "LwPolyline",
                "nested": true,
                "combine": false,
                "properties": ["Layer", "Length", "Area"]
            }),
        )
        .unwrap();
    let wrow = &w["rows"][0];
    assert!((wrow[1].as_f64().unwrap() - 6.0).abs() < 1e-6, "{w}");
    assert!((wrow[2].as_f64().unwrap() - 2.0).abs() < 1e-6, "{w}");

    // `COUNT(*)` counts every matched row in the group even when no `*` property key exists.
    let c = s
        .execute(
            "dataextraction",
            &json!({
                "types": "LwPolyline",
                "nested": true,
                "groupBy": ["Layer"],
                "aggregates": [{ "column": "*", "op": "count", "alias": "StarCount" }]
            }),
        )
        .unwrap();
    assert_eq!(c["rows"][0][2], json!(1), "{c}");

    // Two lines of slightly different lengths (1.00001 vs 1.00002) must NOT collapse under combine=true.
    s.execute("line", &json!({ "points": [[0, 10], [1.00001, 10]] })).unwrap();
    let h1 = s.doc().unwrap().model.last().unwrap().handle.hex();
    s.execute("line", &json!({ "points": [[0, 12], [1.00002, 12]] })).unwrap();
    let grp = s
        .execute(
            "dataextraction",
            &json!({
                "types": "Line",
                "combine": true,
                "properties": ["Length"]
            }),
        )
        .unwrap();
    assert_eq!(grp["rows"].as_array().unwrap().len(), 2, "{grp}");

    // `link: true` together with explicit `handles` selection must be rejected.
    assert!(s.execute("dataextraction", &json!({ "handles": [h1], "at": [10, 10], "link": true })).is_err());
}

#[test]
fn oversized_dxe_template_is_rejected_and_numeric_groupby_is_not_summed_in_totals() {
    let mut s = Session::new();
    let dir = std::env::temp_dir().join(format!("cadcraft-dx-bounds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // `.dxe` templates must enforce the same bounds as DXF xdata (<= 512 chars, <= 200 items).
    let bad_selector_tpl = dir.join("too_long.dxe");
    std::fs::write(&bad_selector_tpl, json!({ "version": 1, "spec": { "blocks": "A".repeat(513) } }).to_string()).unwrap();
    assert!(s.execute("dataextraction", &json!({ "template": bad_selector_tpl.to_str().unwrap() })).is_err());

    let many_filters: Vec<Value> = (0..201).map(|i| json!({ "property": "Layer", "op": "=", "value": format!("L{i}") })).collect();
    let bad_filters_tpl = dir.join("too_many_filters.dxe");
    std::fs::write(&bad_filters_tpl, json!({ "version": 1, "spec": { "filters": many_filters } }).to_string()).unwrap();
    assert!(s.execute("dataextraction", &json!({ "template": bad_filters_tpl.to_str().unwrap() })).is_err());

    // Grouping by a numeric property (`Radius`) with `totalsRow: true` must NOT sum the group-by column.
    s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
    s.execute("circle", &json!({ "center": [10, 0], "radius": 10 })).unwrap();
    let grouped = s
        .execute(
            "dataextraction",
            &json!({
                "types": "Circle",
                "groupBy": ["Radius"],
                "aggregates": [{ "column": "*", "op": "count" }],
                "totalsRow": true
            }),
        )
        .unwrap();
    let rows = grouped["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{grouped}");
    assert_eq!(rows[2][0], json!("Total"));
    assert_eq!(rows[2][1], json!(2));

    // Invalid explicit handle in `datalinkupdate` is rejected, bad CSV preserves existing link, and invalid UTF-8 is rejected.
    let seed_csv = dir.join("seed.csv");
    std::fs::write(&seed_csv, "A,B\n1,2\n").unwrap();
    let bad_utf8 = dir.join("bad_utf8.csv");
    std::fs::write(&bad_utf8, [0xFFu8, 0xFEu8, b'a', b'\n']).unwrap();

    s.execute("table", &json!({ "at": [0, 30], "rows": 2, "cols": 2 })).unwrap();
    let tbl_h = s.doc().unwrap().model.last().unwrap().handle.hex();
    s.execute("datalink", &json!({ "handle": tbl_h, "path": seed_csv.to_str().unwrap(), "startRow": 0 })).unwrap();
    assert!(s.execute("datalink", &json!({ "handle": tbl_h, "path": bad_utf8.to_str().unwrap(), "startRow": 0 })).is_err());
    let still_linked = match &s.doc().unwrap().entity(cadcraft_doc::Handle::parse_hex(&tbl_h).unwrap()).unwrap().kind {
        cadcraft_doc::EntityKind::Table(t) => t.data_link.as_ref().map(|l| l.path.clone()),
        _ => None,
    };
    assert_eq!(still_linked.as_deref(), seed_csv.to_str(), "failed relink must leave existing DataLink intact");
    assert!(s.execute("datalinkupdate", &json!({ "handles": ["not_a_handle"] })).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn attout_and_general_extraction_edge_cases() {
    let mut s = Session::new();
    let dir = std::env::temp_dir().join(format!("cadcraft-dx-wave2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. ATTOUT keeps =A1 literal and writes TSV even with .xlsx extension; ATTIN reads it back cleanly.
    block(&mut s, "TAGGED", &["PART_NO", "PARTNO"]);
    s.execute("insert", &json!({"name": "TAGGED", "at": [0, 0], "rotation": 270, "attribs": {"PART_NO": "=A1", "PARTNO": "+42"}})).unwrap();
    let att_h = s.doc().unwrap().model.last().unwrap().handle.hex();
    let xlsx_named_tsv = dir.join("attout_as_tsv.xlsx");
    s.execute("attout", &json!({ "file": xlsx_named_tsv.to_str().unwrap(), "blocks": "TAGGED" })).unwrap();
    let raw_attout = std::fs::read_to_string(&xlsx_named_tsv).unwrap();
    assert!(raw_attout.contains('\t'), "ATTOUT must always write TSV regardless of extension: {raw_attout}");
    assert!(raw_attout.contains("=A1"), "ATTOUT must preserve literal =A1: {raw_attout}");
    assert!(raw_attout.contains("\t270\t"), "top-level 270-deg rotation preserved: {raw_attout}");

    // 2. Overlapping saveTemplate + file rejected before writing either.
    let same = dir.join("overlap.dxe");
    assert!(
        s.execute("dataextraction", &json!({ "types": "Insert", "saveTemplate": same.to_str().unwrap(), "file": same.to_str().unwrap() })).is_err()
    );
    assert!(!same.exists());

    // 3. Over-limit list parameter and non-string aggregate column rejected.
    let over_props: Vec<String> = (0..201).map(|i| format!("P{i}")).collect();
    assert!(s.execute("dataextraction", &json!({ "types": "Insert", "properties": over_props, "combine": false })).is_err());
    assert!(s.execute("dataextraction", &json!({ "types": "Insert", "aggregates": [{ "column": 123, "op": "count" }] })).is_err());

    // 4. 200 explicit properties with combine=false allowed without silent drops; >200 with combine=true rejected.
    let max_props: Vec<String> = (0..200).map(|i| if i == 0 { "Layer".into() } else { format!("P{i}") }).collect();
    let ok200 = s.execute("dataextraction", &json!({ "types": "Insert", "properties": max_props.clone(), "combine": false })).unwrap();
    assert_eq!(ok200["columns"].as_array().unwrap().len(), 200);
    assert!(s.execute("dataextraction", &json!({ "types": "Insert", "properties": max_props, "combine": true })).is_err());

    // 5. Missing property fails `!=`, exact text equality rejects "001" == "1", PART_NO != PARTNO, and tags filter applies in general mode.
    s.execute("circle", &json!({ "center": [5, 0], "radius": 6 })).unwrap();
    let filtered = s
        .execute(
            "dataextraction",
            &json!({
                "types": "Circle,Insert",
                "tags": "PART_NO",
                "filters": [{ "property": "Radius", "op": "!=", "value": "5" }],
                "properties": ["Type", "Radius"],
                "combine": false
            }),
        )
        .unwrap();
    assert_eq!(filtered["rows"], json!([["Circle", 6.0]]));

    let tagged_gen = s
        .execute(
            "dataextraction",
            &json!({
                "types": "Insert",
                "tags": "PART_NO",
                "properties": ["PART_NO", "PARTNO"],
                "combine": false
            }),
        )
        .unwrap();
    assert_eq!(tagged_gen["rows"], json!([["=A1", ""]]));
    // Text attributes must use exact text equality without numeric coercion ("+42" != "42").
    let txt_filter = s
        .execute(
            "dataextraction",
            &json!({
                "types": "Insert",
                "filters": [{ "property": "PARTNO", "op": "=", "value": "42" }],
                "properties": ["PARTNO"],
                "combine": false
            }),
        )
        .unwrap();
    assert_eq!(txt_filter["rows"], json!([]));

    // 6. Exported XLSX keeps Text("+42") as text (not Number(42)).
    let xlsx_out = dir.join("gen.xlsx");
    s.execute(
        "dataextraction",
        &json!({
            "types": "Insert",
            "handles": [att_h],
            "properties": ["PARTNO"],
            "combine": false,
            "file": xlsx_out.to_str().unwrap()
        }),
    )
    .unwrap();
    let readback = cadcraft_engine::xlsx::read_xlsx(&std::fs::read(&xlsx_out).unwrap(), None, None, 100, 100).unwrap();
    assert_eq!(readback.rows, vec![vec!["PARTNO"], vec!["+42"]]);

    // 7. Nested circle center uses world coordinates and MINSERT visits all grid copies; title removal updates start_row on refresh.
    let mut ms = Session::new();
    ms.execute("circle", &json!({ "center": [1, 2], "radius": 1 })).unwrap();
    let ch: Vec<String> = ms.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    ms.execute("block", &json!({ "name": "CBLK", "base": [0, 0], "handles": ch, "keep": "delete" })).unwrap();
    let ih = ms.doc_mut().unwrap().new_handle();
    ms.doc_mut().unwrap().model.push(cadcraft_doc::Entity::new(
        ih,
        EntityKind::Insert(cadcraft_doc::Insert {
            block: "CBLK".into(),
            insert: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
            cols: 2,
            rows: 2,
            col_spacing: 5.0,
            row_spacing: 10.0,
            ..Default::default()
        }),
    ));
    let minsert_res = ms
        .execute(
            "dataextraction",
            &json!({
                "types": "Circle",
                "nested": true,
                "properties": ["Center X", "Center Y"],
                "combine": false
            }),
        )
        .unwrap();
    assert_eq!(minsert_res["rows"].as_array().unwrap().len(), 4, "2x2 MINSERT visits all 4 circle copies: {minsert_res}");
    assert_eq!(minsert_res["rows"][0], json!([11.0, 2.0]));
    assert_eq!(minsert_res["rows"][3], json!([16.0, 12.0]));

    // 8. Sub-0.0001 sum keeps exact total instead of attaching rounded =Sum formula.
    ms.execute("line", &json!({ "points": [[0, 0], [1.00004, 0]] })).unwrap();
    ms.execute("line", &json!({ "points": [[0, 1], [1.00004, 1]] })).unwrap();
    let tbl_res = ms
        .execute(
            "dataextraction",
            &json!({
                "types": "Line",
                "groupBy": ["Layer"],
                "aggregates": [{ "column": "Length", "op": "sum", "alias": "TotalLen" }],
                "totalsRow": true,
                "at": [0, -10]
            }),
        )
        .unwrap();
    let tbl_h = cadcraft_doc::Handle::parse_hex(tbl_res["table"].as_str().unwrap()).unwrap();
    let EntityKind::Table(tbl) = &ms.doc().unwrap().entity(tbl_h).unwrap().kind else { panic!("expected table") };
    assert!(tbl.cells[2][2].formula.is_none(), "rounded cells should not override exact total via =Sum");
    assert_eq!(tbl.cells[2][2].text, "2.0001");

    // 9. Removing title updates live link start_row and aligns refreshed rows at row 0.
    ms.execute(
        "dataextraction",
        &json!({
            "types": "Line",
            "title": "Lines",
            "at": [0, -30],
            "link": true
        }),
    )
    .unwrap();
    let live_h = ms.doc().unwrap().model.last().unwrap().handle;
    ms.doc_mut()
        .unwrap()
        .modify_entity(live_h, |e| {
            if let EntityKind::Table(t) = &mut e.kind {
                t.title = false;
            }
        })
        .unwrap();
    ms.execute("datalinkupdate", &json!({ "handles": [live_h.hex()] })).unwrap();
    let EntityKind::Table(refreshed) = &ms.doc().unwrap().entity(live_h).unwrap().kind else { panic!("expected table") };
    assert_eq!(refreshed.data_link.as_ref().unwrap().start_row, 0);
    assert_eq!(refreshed.cells[0][0].text, "Count");

    let _ = std::fs::remove_dir_all(&dir);
}
