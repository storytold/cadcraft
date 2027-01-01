//! A saved layer state follows a layer that is renamed, as AutoCAD's does (it holds layers by
//! handle), and never sets a later layer that takes the old name (#4414).

use cadcraft_engine::Session;
use cadcraft_engine::doc::Drawing;
use cadcraft_engine::doc::color::Color;
use serde_json::json;

const SAVED: Color = Color::Index(2);
const CHANGED: Color = Color::Index(5);
const UNRELATED: Color = Color::Index(3);

/// Layer GUIDE, saved in the state PRESET in one colour and since given another.
fn drawing() -> Session {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "GUIDE", "color": 2 })).unwrap();
    s.execute("layerstate.save", &json!({ "name": "PRESET" })).unwrap();
    s.execute("layer.set", &json!({ "name": "GUIDE", "color": 5 })).unwrap();
    s
}

fn add_unrelated_guide(s: &mut Session) {
    s.execute("layer.new", &json!({ "name": "GUIDE", "color": 3 })).unwrap();
}

fn restore(s: &mut Session) {
    s.execute("layerstate.restore", &json!({ "name": "PRESET" })).unwrap();
}

fn color(s: &Session, layer: &str) -> Option<Color> {
    s.doc().unwrap().layer(layer).map(|l| l.color)
}

fn reopened(d: &Drawing, name: &str) -> Session {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read(&cadcraft_io::write(d, name).unwrap(), name).unwrap(), name, None);
    s
}

#[test]
fn restoring_reaches_the_renamed_layer_and_not_one_that_took_its_name() {
    type Rename = fn(&mut Session);
    let ways: [(&str, Rename); 4] = [
        ("layer.set", |s| drop(s.execute("layer.set", &json!({ "name": "guide", "newName": "RENAMED" })).unwrap())),
        ("rename", |s| drop(s.execute("rename", &json!({ "table": "layer", "from": "GUIDE", "to": "RENAMED" })).unwrap())),
        ("-LAYER", |s| s.script("-LAYER R GUIDE\nRENAMED\n\n").unwrap()),
        ("-RENAME", |s| s.script("-RENAME LA GUIDE\nRENAMED\n").unwrap()),
    ];
    for (way, rename) in ways {
        let mut s = drawing();
        rename(&mut s);
        assert_eq!((color(&s, "RENAMED"), color(&s, "GUIDE")), (Some(CHANGED), None), "{way} renamed the layer");
        add_unrelated_guide(&mut s);
        restore(&mut s);
        assert_eq!((color(&s, "RENAMED"), color(&s, "GUIDE")), (Some(SAVED), Some(UNRELATED)), "{way}");
    }
}

#[test]
fn a_state_follows_a_rename_through_a_save() {
    for name in ["x.dxf", "x.dwg"] {
        let mut s = drawing();
        s.execute("layer.set", &json!({ "name": "GUIDE", "newName": "RENAMED" })).unwrap();
        let mut s = reopened(s.doc().unwrap(), name);
        add_unrelated_guide(&mut s);
        restore(&mut s);
        assert_eq!((color(&s, "RENAMED"), color(&s, "GUIDE")), (Some(SAVED), Some(UNRELATED)), "{name}");
    }
}

#[test]
fn undoing_a_rename_takes_the_state_back_with_the_layer() {
    let mut s = drawing();
    let before = s.doc().unwrap().layer_states.clone();
    s.execute("layer.set", &json!({ "name": "GUIDE", "newName": "RENAMED" })).unwrap();
    let after = s.doc().unwrap().layer_states.clone();
    assert_ne!(before, after);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().layer_states, before);
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().layer_states, after);
    s.execute("undo", &json!({})).unwrap();
    restore(&mut s);
    assert_eq!(color(&s, "GUIDE"), Some(SAVED));
}

#[test]
fn the_current_layer_a_state_restores_follows_its_rename() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "GUIDE", "current": true })).unwrap();
    s.execute("layerstate.save", &json!({ "name": "PRESET" })).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("layer.set", &json!({ "name": "GUIDE", "newName": "RENAMED" })).unwrap();
    add_unrelated_guide(&mut s);
    restore(&mut s);
    assert_eq!(s.doc().unwrap().header.str("CLAYER", ""), "RENAMED");
}

/// A layer deleted since the state was saved leaves its entry behind: a layer renamed to that
/// name is not the one the entry was saved from.
#[test]
fn a_layer_renamed_to_a_deleted_layers_name_keeps_its_own_entry() {
    let mut s = Session::new();
    for (name, color) in [("GUIDE", 2), ("GONE", 3)] {
        s.execute("layer.new", &json!({ "name": name, "color": color, "current": name == "GONE" })).unwrap();
    }
    s.execute("layerstate.save", &json!({ "name": "PRESET" })).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("layer.delete", &json!({ "name": "GONE" })).unwrap();
    s.execute("layer.set", &json!({ "name": "GUIDE", "color": 5, "newName": "GONE" })).unwrap();
    restore(&mut s);
    assert_eq!(color(&s, "GONE"), Some(SAVED));
    assert_eq!(s.doc().unwrap().header.str("CLAYER", ""), "0");
}

#[test]
fn a_rename_in_letter_case_alone_keeps_the_entry() {
    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "GUIDE", "newName": "Guide" })).unwrap();
    restore(&mut s);
    assert_eq!(color(&s, "Guide"), Some(SAVED));
}
