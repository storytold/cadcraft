//! Unit tests for CAD Standards symbol diffing, option parsing, and mapping presets.

use std::collections::BTreeMap;

use cadcraft_color::Color;
use cadcraft_doc::{DashElement, DimStyle, Layer, Linetype, Lineweight, TextStyle};
use serde_json::json;

use super::audit::{diff_dim_style, diff_layer, diff_linetype, diff_text_style};
use super::laytrans::MappingFile;
use super::{MAPPING_VERSION, path_list_param, strict_bool};

#[test]
fn parses_path_lists_and_bool_flags() {
    assert_eq!(path_list_param("standards", &json!({ "path": "a.dws", "paths": ["b.dws"] }), "path", "paths").unwrap(), vec!["a.dws", "b.dws"]);
    assert!(path_list_param("standards", &json!({ "path": 12 }), "path", "paths").is_err());
    assert!(strict_bool("checkstandards", &json!({ "fix": true }), "fix", false).unwrap());
    assert!(strict_bool("checkstandards", &json!({ "fix": "yes" }), "fix", false).is_err());
}

#[test]
fn mapping_file_roundtrips_and_validates_version() {
    let mut mappings = BTreeMap::new();
    mappings.insert("OLD_WALL".into(), "A-WALL".into());
    mappings.insert("OLD_DOOR".into(), "A-DOOR".into());
    let file = MappingFile { version: MAPPING_VERSION, mappings: mappings.clone() };
    let bytes = file.to_bytes("laytrans").unwrap();
    let parsed = MappingFile::from_bytes("laytrans", &bytes).unwrap();
    assert_eq!(parsed.mappings, mappings);

    assert!(MappingFile::from_bytes("laytrans", br#"{"cadcraftLayerMapping":99,"mappings":{}}"#).is_err());
    assert!(MappingFile::from_bytes("laytrans", br#"{"mappings":{}}"#).is_err());
}

#[test]
fn diffs_detect_layer_text_dim_and_linetype_mismatches() {
    let std_layer = Layer { color: Color::Index(1), lineweight: Lineweight::Mm100(35), plot: false, ..Layer::new("A-WALL") };
    let actual_layer = Layer::new("a-wall");
    assert_eq!(diff_layer(&actual_layer, &std_layer).len(), 3);

    let std_ts = TextStyle { font: "arial.ttf".into(), height: 2.5, ..TextStyle::default() };
    let actual_ts = TextStyle::default();
    assert_eq!(diff_text_style(&actual_ts, &std_ts).len(), 2);

    let std_ds = DimStyle { scale: 2.0, decimals: 2, ..DimStyle::default() };
    let actual_ds = DimStyle::default();
    assert_eq!(diff_dim_style(&actual_ds, &std_ds).len(), 2);

    let std_lt = Linetype { name: "DASHED".into(), description: "Dashed".into(), pattern: vec![DashElement::dash(0.5), DashElement::dash(-0.25)] };
    let actual_lt = Linetype::simple("DASHED", "Old", &[0.5, -0.5]);
    assert_eq!(diff_linetype(&actual_lt, &std_lt).len(), 2);
}
