//! Integration tests for SHEETSET (`.cset` persistence, CRUD, renumbering, attribute
//! synchronization, batch PDF publishing, multi-drawing eTransmit packaging, and AutomationRoots).

use std::path::{Path, PathBuf};

use cadcraft_doc::EntityKind;
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, base64_decode, set_io};
use cadcraft_engine::file_access::{AutomationRoots, confine};
use serde_json::json;

struct TempFolder(PathBuf);

impl std::ops::Deref for TempFolder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_folder(tag: &str) -> TempFolder {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("sheetset-it").join(format!("{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    TempFolder(dir)
}

fn install_io() {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
    });
}

fn write_titleblock_dxf(path: &Path, num_val: &str, title_val: &str, proj_val: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let mut s = Session::new();
    for (i, tag) in ["SHEET_NUMBER", "SHEET_TITLE", "PROJECT_NO"].iter().enumerate() {
        s.execute("attdef", &json!({ "tag": tag, "prompt": tag, "default": "0", "at": [0, i as f64 * 5.0], "height": 2.5 })).unwrap();
    }
    s.execute("line", &json!({ "points": [[0, 0], [100, 0]] })).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({ "name": "TITLEBLOCK", "base": [0, 0], "handles": hs, "keep": "delete" })).unwrap();
    s.execute(
        "insert",
        &json!({
            "name": "TITLEBLOCK",
            "at": [0, 0],
            "attribs": {
                "SHEET_NUMBER": num_val,
                "SHEET_TITLE": title_val,
                "PROJECT_NO": proj_val
            }
        }),
    )
    .unwrap();
    s.execute("saveas", &json!({ "path": path.to_string_lossy() })).unwrap();
}

fn zip_names(bytes: &[u8]) -> Vec<String> {
    let arch = craft_zip::Archive::open(bytes, craft_zip::Limits { max_entries: 500, max_total_bytes: 64 << 20 }).unwrap();
    arch.names().map(|n| n.into_owned()).collect()
}

#[test]
fn sheetset_crud_save_open_reorder_and_renumber() {
    install_io();
    let dir = temp_folder("crud");
    let d1 = dir.join("arch-plan.dxf");
    let d2 = dir.join("arch-sec.dxf");
    write_titleblock_dxf(&d1, "00", "Old", "P0");
    write_titleblock_dxf(&d2, "00", "Old2", "P0");

    let cset = dir.join("project.cset");
    let mut s = Session::empty();

    let created = s.execute("sheetset", &json!({ "action": "new", "name": "Tower A", "description": "Core & Shell" })).unwrap();
    assert_eq!(created["open"], json!(true));
    assert_eq!(created["sheetSet"]["cadcraftSheetSet"], json!(1));
    assert_eq!(created["sheetSet"]["name"], json!("Tower A"));

    let sub = s.execute("sheetset", &json!({ "action": "addSubset", "name": "Architectural" })).unwrap();
    let sid = sub["subset"]["id"].as_str().unwrap().to_string();

    let sh1 =
        s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d1.to_string_lossy(), "title": "Floor Plan", "subsetId": sid })).unwrap();
    let id1 = sh1["sheet"]["id"].as_str().unwrap().to_string();

    let sh2 =
        s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d2.to_string_lossy(), "title": "Section A", "subsetId": sid })).unwrap();
    let id2 = sh2["sheet"]["id"].as_str().unwrap().to_string();

    s.execute("sheetset", &json!({ "action": "reorderSheets", "ids": [id2.clone(), id1.clone()] })).unwrap();
    let renum = s.execute("sheetset", &json!({ "action": "renumber", "subsetId": sid, "prefix": "A-", "start": 101, "pad": 3 })).unwrap();
    assert_eq!(renum["updated"], json!(2));
    assert_eq!(renum["sheetSet"]["sheets"][0]["id"], json!(id2));
    assert_eq!(renum["sheetSet"]["sheets"][0]["number"], json!("A-101"));
    assert_eq!(renum["sheetSet"]["sheets"][1]["number"], json!("A-102"));

    s.execute("sheetset", &json!({ "action": "setProperty", "name": "PROJECT_NO", "value": "2026-04" })).unwrap();
    s.execute("sheetset", &json!({ "action": "save", "path": cset.to_string_lossy() })).unwrap();
    assert!(cset.is_file());

    // Close and reload in a fresh session.
    s.execute("sheetset", &json!({ "action": "close" })).unwrap();
    let closed = s.execute("sheetset", &json!({ "action": "info" })).unwrap();
    assert_eq!(closed["open"], json!(false));

    let mut s2 = Session::empty();
    let reopened = s2.execute("sheetset", &json!({ "action": "open", "path": cset.to_string_lossy() })).unwrap();
    assert_eq!(reopened["sheetSet"]["name"], json!("Tower A"));
    assert_eq!(reopened["sheetSet"]["sheets"].as_array().unwrap().len(), 2);
    assert_eq!(reopened["sheetSet"]["properties"]["PROJECT_NO"], json!("2026-04"));

    // Corrupt / wrong-version .cset files are cleanly rejected.
    let bad_cset = dir.join("bad.cset");
    std::fs::write(&bad_cset, r#"{"cadcraftSheetSet": 99, "name": "Future"}"#).unwrap();
    assert!(s2.execute("sheetset", &json!({ "action": "open", "path": bad_cset.to_string_lossy() })).is_err());

    // Removing the subset reparents sheets cleanly without losing them.
    let after_rm = s2.execute("sheetset", &json!({ "action": "removeSubset", "id": sid })).unwrap();
    assert!(after_rm["sheetSet"]["subsets"].as_array().unwrap().is_empty());
    assert_eq!(after_rm["sheetSet"]["sheets"].as_array().unwrap().len(), 2);

    // Multi-node subset cycles (`A -> B -> A`) are rejected.
    let cycle_cset = dir.join("cycle.cset");
    std::fs::write(
        &cycle_cset,
        r#"{"cadcraftSheetSet":1,"name":"Cycle","subsets":[{"id":"a","name":"A","parentId":"b"},{"id":"b","name":"B","parentId":"a"}],"sheets":[]}"#,
    )
    .unwrap();
    assert!(s2.execute("sheetset", &json!({ "action": "open", "path": cycle_cset.to_string_lossy() })).is_err());

    // Invalid reorderSheets preserves existing sheet order cleanly without mutating state.
    let before_order: Vec<String> = s2.sheet_set.as_ref().unwrap().data.sheets.iter().map(|sh| sh.id.clone()).collect();
    assert!(s2.execute("sheetset", &json!({ "action": "reorderSheets", "ids": [id2.clone(), "missing"] })).is_err());
    let after_order: Vec<String> = s2.sheet_set.as_ref().unwrap().data.sheets.iter().map(|sh| sh.id.clone()).collect();
    assert_eq!(before_order, after_order);

    // Failed `new` (e.g. overwrite: false onto existing file) leaves active sheet set untouched.
    assert!(
        s2.execute("sheetset", &json!({ "action": "new", "name": "OverwriteFail", "path": cset.to_string_lossy(), "overwrite": false })).is_err()
    );
    assert_eq!(s2.sheet_set.as_ref().unwrap().data.name, "Tower A");
}

#[test]
fn sheetset_syncs_attributes_publishes_pdfs_and_packages_etransmit() {
    install_io();
    let dir = temp_folder("ops");
    let d1 = dir.join("s1.dxf");
    let d2 = dir.join("s2.dxf");
    write_titleblock_dxf(&d1, "OLD-1", "Old Title 1", "P-OLD");
    write_titleblock_dxf(&d2, "OLD-2", "Old Title 2", "P-OLD");

    let mut s = Session::empty();
    s.execute("sheetset", &json!({ "action": "new", "name": "PermitSet" })).unwrap();
    s.execute("sheetset", &json!({ "action": "setProperty", "name": "PROJECT_NO", "value": "PRJ-77" })).unwrap();
    s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d1.to_string_lossy(), "number": "A-101", "title": "Ground Plan" })).unwrap();
    s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d2.to_string_lossy(), "number": "A-102", "title": "Roof Plan" })).unwrap();

    // Sync attributes writes updated tags into both drawings on disk.
    let sync = s.execute("sheetset", &json!({ "action": "syncAttributes" })).unwrap();
    assert_eq!(sync["sheetsProcessed"], json!(2));
    assert_eq!(sync["attributesUpdated"], json!(6));

    let reloaded = cadcraft_io::read(&std::fs::read(&d1).unwrap(), d1.to_str().unwrap()).unwrap();
    let EntityKind::Insert(ins) = &reloaded.model.iter().next().unwrap().kind else { panic!("expected Insert") };
    assert_eq!(ins.attribs[0].text.value, "A-101");
    assert_eq!(ins.attribs[1].text.value, "Ground Plan");
    assert_eq!(ins.attribs[2].text.value, "PRJ-77");

    // Batch publish outputs per-sheet PDFs unconditionally and refuses accidental overwrites by default.
    let pdf_base = dir.join("out").join("Permit");
    let ok = s.execute("sheetset", &json!({ "action": "publish", "path": pdf_base.to_string_lossy() })).unwrap();
    assert_eq!(ok["sheets"].as_array().unwrap().len(), 2);
    assert!(dir.join("out").join("Permit-A-101-Ground_Plan.pdf").is_file());
    assert!(dir.join("out").join("Permit-A-102-Roof_Plan.pdf").is_file());
    assert!(
        s.execute("sheetset", &json!({ "action": "publish", "path": pdf_base.to_string_lossy() })).is_err(),
        "existing PDFs must refuse overwrite by default"
    );
    let ok2 = s.execute("sheetset", &json!({ "action": "publish", "path": pdf_base.to_string_lossy(), "overwrite": true })).unwrap();
    assert_eq!(ok2["sheets"].as_array().unwrap().len(), 2);

    // Multi-drawing eTransmit packages both sheets, .cset manifest, and report into a valid ZIP.
    let zip_out = dir.join("PermitSet.zip");
    let etx = s.execute("sheetset", &json!({ "action": "etransmit", "path": zip_out.to_string_lossy(), "overwrite": true })).unwrap();
    assert!(zip_out.is_file());
    assert!(etx["summary"]["found"].as_u64().unwrap() >= 2);
    let zip_bytes = std::fs::read(&zip_out).unwrap();
    let names = zip_names(&zip_bytes);
    assert!(names.iter().any(|n| n == "transmittal-report.txt"));
    assert!(names.iter().any(|n| n == "PermitSet.cset"));
    assert!(names.iter().any(|n| n.ends_with("s1.dxf")));
    assert!(names.iter().any(|n| n.ends_with("s2.dxf")));

    // Packaged `.cset` rewrites sheet `drawingPath` entries to archive-relative filenames.
    let mut arch = craft_zip::Archive::open(&zip_bytes, craft_zip::Limits { max_entries: 500, max_total_bytes: 64 << 20 }).unwrap();
    let pkg_cset_bytes = arch.read("PermitSet.cset", 4 << 20).unwrap().unwrap();
    let pkg_cset: serde_json::Value = serde_json::from_slice(&pkg_cset_bytes).unwrap();
    assert_eq!(pkg_cset["sheets"][0]["drawingPath"], json!("s1.dxf"));
    assert_eq!(pkg_cset["sheets"][1]["drawingPath"], json!("s2.dxf"));

    // Base64 ZIP mode when `path` is omitted decodes cleanly too.
    let mem = s.execute("sheetset", &json!({ "action": "etransmit" })).unwrap();
    let raw = base64_decode(mem["data"].as_str().unwrap()).unwrap();
    assert!(!zip_names(&raw).is_empty());
}

#[test]
fn sheetset_respects_automation_roots() {
    install_io();
    let allowed = temp_folder("roots-allowed");
    let blocked = temp_folder("roots-blocked");
    let outside_dxf = blocked.join("secret.dxf");
    write_titleblock_dxf(&outside_dxf, "01", "Outside", "X");

    let roots = AutomationRoots::new(Some(&allowed), Some(&allowed)).unwrap();
    confine(roots.as_ref(), || {
        let mut s = Session::empty();
        assert!(s.execute("sheetset", &json!({ "action": "new", "name": "Test", "path": blocked.join("no.cset").to_string_lossy() })).is_err());
        s.execute("sheetset", &json!({ "action": "new", "name": "Test" })).unwrap();
        s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": outside_dxf.to_string_lossy(), "title": "S1" })).unwrap();
        assert!(s.execute("sheetset", &json!({ "action": "etransmit" })).is_err());
    });
}

#[test]
fn sheetset_review_guards_validation_bounds_default_numbers_and_filtered_manifest() {
    install_io();
    let dir = temp_folder("review-guards");
    let d1 = dir.join("a1.dxf");
    let d2 = dir.join("secret/excluded.dxf");
    write_titleblock_dxf(&d1, "01", "Included", "A");
    write_titleblock_dxf(&d2, "02", "Excluded", "B");

    // 1. Default sheet numbering does not collide after removing a middle sheet.
    let mut s = Session::empty();
    s.execute("sheetset", &json!({ "action": "new", "name": "Tower" })).unwrap();
    s.execute("sheetset", &json!({ "action": "addSubset", "name": "KeepSub" })).unwrap();
    s.execute("sheetset", &json!({ "action": "addSubset", "name": "DropSub" })).unwrap();
    let subs = s.session_sheet_set_subset_ids();
    let sh1 =
        s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d1.to_string_lossy(), "subsetId": subs.0 })).unwrap()["sheet"]["id"]
            .as_str()
            .unwrap()
            .to_string();
    let sh2 =
        s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d2.to_string_lossy(), "subsetId": subs.1 })).unwrap()["sheet"]["id"]
            .as_str()
            .unwrap()
            .to_string();
    let sh3 =
        s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d1.to_string_lossy(), "subsetId": subs.0 })).unwrap()["sheet"]["id"]
            .as_str()
            .unwrap()
            .to_string();
    assert_eq!(s.sheet_set.as_ref().unwrap().data.sheets.iter().find(|x| x.id == sh3).unwrap().number, "03");

    s.execute("sheetset", &json!({ "action": "removeSheet", "id": sh2 })).unwrap();
    let sh4_num = s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": d2.to_string_lossy(), "subsetId": subs.1 })).unwrap()["sheet"]
        ["number"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(sh4_num, "04", "removed middle sheet must not cause next default number to collide with `03`");

    // 2. Filtered `sheetIds` eTransmit omits excluded sheets and their unreferenced subsets from packaged `.cset`.
    let zip_path = dir.join("filtered.zip");
    s.execute("sheetset", &json!({ "action": "etransmit", "path": zip_path.to_string_lossy(), "sheetIds": [sh1] })).unwrap();
    let zip_bytes = std::fs::read(&zip_path).unwrap();
    let mut arch = craft_zip::Archive::open(&zip_bytes, craft_zip::Limits { max_entries: 500, max_total_bytes: 64 << 20 }).unwrap();
    let pkg_cset_bytes = arch.read("Tower.cset", 4 << 20).unwrap().unwrap();
    let pkg_cset: serde_json::Value = serde_json::from_slice(&pkg_cset_bytes).unwrap();
    assert_eq!(pkg_cset["sheets"].as_array().unwrap().len(), 1);
    assert_eq!(pkg_cset["sheets"][0]["drawingPath"], json!("a1.dxf"));
    assert_eq!(pkg_cset["subsets"].as_array().unwrap().len(), 1);
    assert_eq!(pkg_cset["subsets"][0]["name"], json!("KeepSub"));

    // 3. `.cset` validation rejects oversized text fields, paths, and unsupported pageSetupOverride.
    let too_long_text = "x".repeat(600);
    let too_long_path = "a".repeat(5000);
    for bad_cset in [
        json!({ "cadcraftSheetSet": 1, "name": "Bad", "description": too_long_text, "sheets": [] }),
        json!({ "cadcraftSheetSet": 1, "name": "Bad", "pageSetupOverride": too_long_text, "sheets": [] }),
        json!({ "cadcraftSheetSet": 1, "name": "Bad", "sheets": [{ "id": "sh-1", "title": too_long_text, "drawingPath": "a.dxf" }] }),
        json!({ "cadcraftSheetSet": 1, "name": "Bad", "sheets": [{ "id": "sh-1", "title": "A", "drawingPath": too_long_path }] }),
        json!({ "cadcraftSheetSet": 1, "name": "Bad", "sheets": [{ "id": "sh-1", "title": "A", "drawingPath": "a.dxf", "properties": { "K": too_long_text } }] }),
    ] {
        let bad_path = dir.join("bad.cset");
        std::fs::write(&bad_path, bad_cset.to_string()).unwrap();
        assert!(s.execute("sheetset", &json!({ "action": "open", "path": bad_path.to_string_lossy() })).is_err());
    }

    // 4. Save As to another folder rebases relative `drawingPath`, renumber validates atomically, and pageSetupOverride is rejected.
    let cset_a = dir.join("proj/a.cset");
    s.execute("sheetset", &json!({ "action": "new", "name": "RelBase", "path": cset_a.to_string_lossy() })).unwrap();
    s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": "../sub/a1.dxf", "number": "01" })).unwrap();
    let cset_b = dir.join("other/sub2/b.cset");
    let saved_b = s.execute("sheetset", &json!({ "action": "save", "path": cset_b.to_string_lossy() })).unwrap();
    assert_eq!(saved_b["sheetSet"]["sheets"][0]["drawingPath"], json!("../../sub/a1.dxf"));
    assert!(s.execute("sheetset", &json!({ "action": "updateMeta", "pageSetupOverride": "A1-PDF" })).is_err());
    assert!(s.execute("sheetset", &json!({ "action": "renumber", "start": u64::MAX })).is_ok());
    s.execute("sheetset", &json!({ "action": "addSheet", "drawingPath": "../../sub/a1.dxf", "number": "02" })).unwrap();
    assert!(s.execute("sheetset", &json!({ "action": "renumber", "start": u64::MAX })).is_err());
    assert!(s.execute("sheetset", &json!({ "action": "renumber", "prefix": "P".repeat(511), "start": 1 })).is_err());
}

trait SessionTestExt {
    fn session_sheet_set_subset_ids(&self) -> (String, String);
}

impl SessionTestExt for Session {
    fn session_sheet_set_subset_ids(&self) -> (String, String) {
        let ss = self.sheet_set.as_ref().unwrap();
        (ss.data.subsets[0].id.clone(), ss.data.subsets[1].id.clone())
    }
}
