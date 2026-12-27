//! LAYUNISO turns on the layers LAYISO turned off. Changes made to the layers in between stay.

use cadcraft_engine::Session;
use cadcraft_engine::doc::color::Color;
use serde_json::json;

#[test]
fn changes_made_while_isolated_stay() {
    let mut s = Session::new();
    for name in ["FURNITURE", "GRID", "WALLS"] {
        s.execute("layer.new", &json!({ "name": name, "current": name == "WALLS" })).unwrap();
    }
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = s.doc().unwrap().model.last().unwrap().handle.hex();
    s.execute("layer.set", &json!({ "name": "GRID", "on": false })).unwrap();
    s.execute("layiso", &json!({ "handles": [line] })).unwrap();
    s.execute("layer.set", &json!({ "name": "WALLS", "color": 1, "locked": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "FURNITURE", "color": 3 })).unwrap();
    s.execute("layuniso", &json!({})).unwrap();

    let d = s.doc().unwrap();
    let layer = |name: &str| d.layer(name).unwrap();
    assert!(layer("FURNITURE").on, "turned on again");
    assert!(!layer("GRID").on, "it was off before LAYISO");
    assert_eq!(layer("FURNITURE").color, Color::Index(3));
    assert_eq!((layer("WALLS").color, layer("WALLS").locked), (Color::Index(1), true));
}
