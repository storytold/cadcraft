//! WBLOCK of a block by name declares the block's own units, not the source drawing's, so a part
//! drawn in metres is not read back as millimetres (#4422).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind};
use serde_json::json;

use crate::temp_dir::TempDir;

const MILLIMETRES: i64 = 4;
const METRES: u8 = 6;

/// A millimetre drawing with the block PART, one line of length 1, declaring `units`.
fn drawing(units: u8) -> Session {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::new();
    s.new_drawing(true);
    let l = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap()["handles"][0].clone();
    s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [l], "keep": "convert" })).unwrap();
    let part = s.doc_mut().unwrap().blocks.values_mut().find(|b| b.name == "PART").unwrap();
    std::sync::Arc::make_mut(part).units = units;
    assert_eq!(insunits(s.doc().unwrap()), MILLIMETRES);
    s
}

fn insunits(d: &Drawing) -> i64 {
    d.header.i64("INSUNITS", -1)
}

fn read(path: &str) -> Drawing {
    cadcraft_io::read(&std::fs::read(path).unwrap(), path).unwrap()
}

/// The units of the file each way of writing PART by name makes, with the block's line unscaled.
fn written_units(units: u8) -> Vec<i64> {
    let dir = TempDir::new("wblock-block-units");
    let mut s = drawing(units);
    let mut paths = Vec::new();
    for cmd in ["wblock", "-wblock"] {
        for ext in ["dxf", "dwg"] {
            let path = dir.path_str(&format!("json{cmd}.{ext}"));
            s.execute(cmd, &json!({ "name": "PART", "path": path })).unwrap();
            paths.push(path);
        }
    }
    let path = dir.path_str("prompts.dwg");
    for input in ["-WBLOCK", &path, "PART"] {
        s.cmdline(input).unwrap();
    }
    paths.push(path);
    assert_eq!(insunits(s.doc().unwrap()), MILLIMETRES, "the source keeps its units");
    paths
        .iter()
        .map(|p| {
            let d = read(p);
            let EntityKind::Line(l) = &d.model.iter().next().unwrap().kind else { panic!("{p}: no line") };
            assert!((l.a.xy().dist(l.b.xy()) - 1.0).abs() < 1e-9, "{p}: the geometry is not scaled");
            insunits(&d)
        })
        .collect()
}

#[test]
fn a_block_with_units_is_written_in_them() {
    for u in written_units(METRES) {
        assert_eq!(u, i64::from(METRES));
    }
}

#[test]
fn a_unitless_block_is_written_in_the_source_drawing_units() {
    for u in written_units(0) {
        assert_eq!(u, MILLIMETRES);
    }
}

#[test]
fn a_block_with_an_unknown_unit_code_is_written_in_the_source_drawing_units() {
    for code in [25, 255] {
        for u in written_units(code) {
            assert_eq!(u, MILLIMETRES);
        }
    }
}

#[test]
fn objects_and_the_whole_drawing_keep_the_source_units() {
    let dir = TempDir::new("wblock-block-units");
    let mut s = drawing(METRES);
    let insert = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    for (i, mut p) in [json!({ "handles": [insert] }), json!({ "name": "*" })].into_iter().enumerate() {
        let path = dir.path_str(&format!("{i}.dxf"));
        p["path"] = json!(path);
        s.execute("wblock", &p).unwrap();
        let d = read(&path);
        assert_eq!(insunits(&d), MILLIMETRES);
        assert_eq!(d.block("PART").unwrap().units, METRES, "the definition keeps its own units");
    }
}
