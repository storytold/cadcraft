//! `importpoints` command tests: CSV/TXT parsing, column roles, point entity creation, and text annotations.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::importpoints::{decode_cp1251, parse_delimiter, parse_sdr_line};
use cadcraft_engine::doc::{EntityKind, Handle};
use serde_json::json;

use crate::temp_dir::TempDir;

#[test]
fn sdr_prefix_split_inside_utf8_is_invalid_not_panic() {
    assert_eq!(parse_sdr_line("abcЖ"), None);
}

#[test]
fn literal_whitespace_delimiters_are_preserved() {
    assert_eq!(parse_delimiter("\t", None), "\t");
    assert_eq!(parse_delimiter(" ", None), " ");
    assert_eq!(parse_delimiter("tab", None), "\t");
    assert_eq!(parse_delimiter("space", None), " ");
}

#[test]
fn empty_custom_delimiter_falls_back_to_comma() {
    assert_eq!(parse_delimiter("custom", Some("")), ",");
    assert_eq!(parse_delimiter("custom", None), ",");
}

#[test]
fn cp1251_mapping_matches_published_table() {
    let bytes = [0x99, 0x9A, 0x9B, 0x9C, 0x9D, 0x9E, 0x9F];
    assert_eq!(decode_cp1251(&bytes), "™љ›њќћџ");
}

#[test]
fn import_points_csv_with_header_skip() {
    let mut s = Session::new();
    let csv = "Name,Easting,Northing,Elevation,Code\n\
               P101,100.5,200.5,15.2,TREE\n\
               P102,150.0,250.0,20.0,BENCHMARK\n";

    let r = s
        .execute(
            "importpoints",
            &json!({
                "text": csv,
                "delimiter": "comma",
                "skip_lines": 1,
                "columns": ["name", "x", "y", "z", "code"],
                "layer": "SURVEY",
                "color": "red",
                "create_points": true,
                "create_labels": true,
                "text_height": 0.5,
                "text_offset": 0.2,
                "z_precision": 2
            }),
        )
        .unwrap();

    assert_eq!(r["imported"], 2);
    assert_eq!(r["points_created"], 2);
    assert_eq!(r["labels_created"], 6);

    let doc = s.doc().unwrap();
    assert!(doc.layer("SURVEY").is_some());

    // Check first imported point
    let h_pt1 = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    let ent_pt1 = doc.entity(h_pt1).unwrap();
    if let EntityKind::Point(pt) = &ent_pt1.kind {
        assert_eq!(pt.p.x, 100.5);
        assert_eq!(pt.p.y, 200.5);
        assert_eq!(pt.p.z, 15.2);
    } else {
        panic!("expected Point entity");
    }
}

#[test]
fn import_points_space_separated_xyz() {
    let mut s = Session::new();
    let text = "10.0 20.0 5.0\n30.0 40.0 10.0\n";

    let r = s
        .execute(
            "importpoints",
            &json!({
                "text": text,
                "delimiter": "space",
                "columns": ["x", "y", "z"],
                "create_points": true,
                "create_labels": false
            }),
        )
        .unwrap();

    assert_eq!(r["imported"], 2);
    assert_eq!(r["points_created"], 2);
    assert_eq!(r["labels_created"], 0);

    let doc = s.doc().unwrap();
    let h_pt1 = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    let ent1 = doc.entity(h_pt1).unwrap();
    if let EntityKind::Point(pt) = &ent1.kind {
        assert_eq!(pt.p.x, 10.0);
        assert_eq!(pt.p.y, 20.0);
        assert_eq!(pt.p.z, 5.0);
    } else {
        panic!("expected Point entity");
    }
}

#[test]
fn import_points_russian_alias() {
    let mut s = Session::new();
    let text = "P1;10.0;20.0\nP2;30.0;40.0\n";

    let r = s
        .execute(
            "импортточек",
            &json!({
                "text": text,
                "delimiter": "semicolon",
                "columns": ["name", "x", "y"]
            }),
        )
        .unwrap();

    assert_eq!(r["imported"], 2);
}

#[test]
fn import_points_decimal_comma_and_bom() {
    let mut s = Session::new();
    let text = "\u{FEFF}P1\t10,5\t20,8\t5,2\nP2\t30,0\t40,0\t10,0\n";

    let r = s
        .execute(
            "importpoints",
            &json!({
                "text": text,
                "delimiter": "tab",
                "columns": ["name", "x", "y", "z"]
            }),
        )
        .unwrap();

    assert_eq!(r["imported"], 2);

    let doc = s.doc().unwrap();
    let h_pt1 = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    let ent1 = doc.entity(h_pt1).unwrap();
    if let EntityKind::Point(pt) = &ent1.kind {
        assert_eq!(pt.p.x, 10.5);
        assert_eq!(pt.p.y, 20.8);
        assert_eq!(pt.p.z, 5.2);
    } else {
        panic!("expected Point entity");
    }
}

#[test]
fn import_points_dot_delimited() {
    let mut s = Session::new();
    let text = "1.2.3\n4.5.6\n";

    let r = s
        .execute(
            "importpoints",
            &json!({
                "text": text,
                "delimiter": "dot",
                "columns": ["x", "y", "z"],
                "create_points": true,
                "create_labels": false
            }),
        )
        .unwrap();

    assert_eq!(r["imported"], 2);
    assert_eq!(r["points_created"], 2);

    let doc = s.doc().unwrap();
    let h_pt1 = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    let ent1 = doc.entity(h_pt1).unwrap();
    if let EntityKind::Point(pt) = &ent1.kind {
        assert_eq!(pt.p.x, 1.0);
        assert_eq!(pt.p.y, 2.0);
        assert_eq!(pt.p.z, 3.0);
    } else {
        panic!("expected Point entity");
    }
}

/// A path read by IMPORTPOINTS is held to the automation roots; the `text` form reads no file.
#[test]
fn import_points_path_is_held_to_the_automation_roots() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};
    let dir = TempDir::new("importpoints-roots");
    std::fs::create_dir_all(dir.join("in")).unwrap();
    let file = dir.file("points.csv", "1,2,3\n");
    let roots = AutomationRoots::new(Some(&dir.join("in")), None).unwrap();
    let mut s = Session::new();

    let e = confine(roots.as_ref(), || s.execute("importpoints", &json!({ "path": file, "columns": ["x", "y", "z"] }))).unwrap_err().to_string();
    assert!(e.contains("outside"), "{e}");

    let r = confine(roots.as_ref(), || s.execute("importpoints", &json!({ "text": "1,2,3\n", "columns": ["x", "y", "z"] }))).unwrap();
    assert_eq!(r["imported"], 1);
}

#[test]
fn import_points_sdr_format() {
    let mut s = Session::new();
    let sdr_text = "08TP0001        200.500         100.500         15.200          TREE\n";

    let r = s
        .execute(
            "importpoints",
            &json!({
                "text": sdr_text,
                "delimiter": "space",
                "coord_nez": true
            }),
        )
        .unwrap();

    assert_eq!(r["imported"], 1);

    let doc = s.doc().unwrap();
    let h_pt1 = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    let ent1 = doc.entity(h_pt1).unwrap();
    if let EntityKind::Point(pt) = &ent1.kind {
        assert_eq!(pt.p.x, 100.5);
        assert_eq!(pt.p.y, 200.5);
        assert_eq!(pt.p.z, 15.2);
    } else {
        panic!("expected Point entity");
    }
}

#[test]
fn import_points_sdr_with_headers() {
    let mut s = Session::new();
    let sdr_text = "00NMSDR33        V04-04.02 10-Nov-26 15:51   113111\n\
                    10NMJOB22       121111\n\
                    06NM1.00000000\n\
                    01NM:GM-52      V01-01    007964GM-52    V01-01    00796431  0.000\n\
                    03NM0.000\n\
                    09F1            I5.300    66.11444  92.82750\n\
                    08TP101             200.500         100.500         15.200          TREE\n\
                    08TP102             300.000         150.000         25.000          BENCHMARK\n";

    let r = s
        .execute(
            "importpoints",
            &json!({
                "text": sdr_text,
                "coord_nez": false
            }),
        )
        .unwrap();

    assert_eq!(r["imported"], 2);

    let doc = s.doc().unwrap();
    let h_pt1 = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    let ent1 = doc.entity(h_pt1).unwrap();
    if let EntityKind::Point(pt) = &ent1.kind {
        assert_eq!(pt.p.x, 200.5);
        assert_eq!(pt.p.y, 100.5);
        assert_eq!(pt.p.z, 15.2);
    } else {
        panic!("expected Point entity");
    }
}
