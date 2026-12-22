//! DIMLAYER: the layer new dimensions go on, whatever layer is current. It is a profile setting,
//! so a user sets it once and every drawing, including ones made from a template, follows it.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use serde_json::{Value, json};

fn set(s: &mut Session, name: &str, value: Value) {
    s.execute("setvar", &json!({ "name": name, "value": value })).unwrap();
}

fn layer_of(s: &Session, h: &Value) -> String {
    let h = Handle::parse_hex(h["handle"].as_str().unwrap()).unwrap();
    s.doc().unwrap().entity(h).unwrap().common.layer.clone()
}

fn session_with_layers() -> Session {
    let mut s = Session::new();
    s.execute("new", &json!({ "metric": true })).unwrap();
    s.execute("layer.new", &json!({ "name": "QUOTE", "color": 3 })).unwrap();
    s.execute("layer.new", &json!({ "name": "CONTORNI" })).unwrap();
    s.execute("layer.current", &json!({ "name": "CONTORNI" })).unwrap();
    s
}

#[test]
fn dimensions_go_on_the_dimlayer_not_the_current_layer() {
    let mut s = session_with_layers();
    let linear = s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [100, 0], "at": [50, 20] })).unwrap();
    assert_eq!(layer_of(&s, &linear), "CONTORNI", "no DIMLAYER: the current layer, as before");

    set(&mut s, "DIMLAYER", json!("QUOTE"));
    let linear = s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [100, 0], "at": [50, 20] })).unwrap();
    let aligned = s.execute("dimaligned", &json!({ "p1": [0, 0], "p2": [60, 80], "at": [-20, 40] })).unwrap();
    let circle = s.execute("circle", &json!({ "center": [200, 200], "radius": 30 })).unwrap();
    let diameter = s.execute("dimdiameter", &json!({ "handle": circle["handle"], "at": [240, 240] })).unwrap();
    let radius = s.execute("dimradius", &json!({ "handle": circle["handle"], "at": [240, 200] })).unwrap();
    let angular = s.execute("dimangular", &json!({ "vertex": [0, 0], "p1": [50, 0], "p2": [0, 50], "at": [30, 30] })).unwrap();
    let ordinate = s.execute("dimordinate", &json!({ "feature": [10, 10], "leader": [10, 40] })).unwrap();
    for (what, r) in
        [("linear", &linear), ("aligned", &aligned), ("diameter", &diameter), ("radius", &radius), ("angular", &angular), ("ordinate", &ordinate)]
    {
        assert_eq!(layer_of(&s, r), "QUOTE", "{what} dimension");
    }
    // A chain and a baseline continue the last linear dimension: they too go on the DIMLAYER.
    let before = s.doc().unwrap().model.iter().count();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, -10] })).unwrap();
    s.execute("dimcontinue", &json!({ "points": [[20, 0]] })).unwrap();
    s.execute("dimbaseline", &json!({ "points": [[30, 0]] })).unwrap();
    let d = s.doc().unwrap();
    let made: Vec<_> = d.model.iter().skip(before).collect();
    assert_eq!(made.len(), 3);
    assert!(made.iter().all(|e| e.common.layer == "QUOTE"), "linear, continue and baseline");

    // Quick dimension makes its dimensions on it too.
    s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap();
    let line = s.doc().unwrap().model.last().unwrap().handle.hex();
    let before = s.doc().unwrap().model.iter().count();
    let q = s.execute("qdim", &json!({ "handles": [line], "at": [305, 20] })).unwrap();
    let made: Vec<_> = s.doc().unwrap().model.iter().skip(before).collect();
    assert_eq!(made.len(), q["handles"].as_array().unwrap().len());
    assert!(!made.is_empty() && made.iter().all(|e| matches!(e.kind, EntityKind::Dimension(_)) && e.common.layer == "QUOTE"));
    // Only dimensions: the circle is on the current layer, which stays the current layer.
    assert_eq!(layer_of(&s, &circle), "CONTORNI");
    assert_eq!(s.doc().unwrap().header.str("CLAYER", "0"), "CONTORNI");

    // "." (or empty) gives the current layer back.
    set(&mut s, "DIMLAYER", json!("."));
    assert_eq!(s.execute("getvar", &json!({ "name": "DIMLAYER" })).unwrap()["value"], json!(""));
    let again = s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [100, 0], "at": [50, 20] })).unwrap();
    assert_eq!(layer_of(&s, &again), "CONTORNI");
}

#[test]
fn a_missing_dimlayer_is_made_and_an_existing_one_is_left_alone() {
    let mut s = session_with_layers();
    set(&mut s, "DIMLAYER", json!("NUOVO"));
    assert!(s.doc().unwrap().layer("NUOVO").is_none(), "setting it makes nothing yet");
    let r = s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert_eq!(layer_of(&s, &r), "NUOVO");
    assert!(s.doc().unwrap().layer("NUOVO").is_some());

    // QUOTE exists with its own colour: the dimension uses it without changing it.
    set(&mut s, "DIMLAYER", json!("QUOTE"));
    let before = s.doc().unwrap().layer("QUOTE").unwrap().color;
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert_eq!(s.doc().unwrap().layer("QUOTE").unwrap().color, before);
}

#[test]
fn a_dimension_made_on_the_dimlayer_can_be_undone() {
    let mut s = session_with_layers();
    set(&mut s, "DIMLAYER", json!("QUOTE"));
    let count = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).count();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert_eq!(count(&s), 1);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(count(&s), 0);
}

#[test]
fn undo_takes_away_the_layer_the_dimension_made() {
    let mut s = session_with_layers();
    set(&mut s, "DIMLAYER", json!("NUOVO"));
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert!(s.doc().unwrap().layer("NUOVO").is_some());
    s.execute("undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().layer("NUOVO").is_none(), "the layer made with the dimension goes with it");
}

#[test]
fn a_dimlayer_that_differs_only_in_case_uses_the_existing_layers_spelling() {
    let mut s = session_with_layers();
    set(&mut s, "DIMLAYER", json!("quote"));
    let r = s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert_eq!(layer_of(&s, &r), "QUOTE", "the layer table's spelling, not the typed one");
    assert!(s.doc().unwrap().layers.iter().filter(|l| l.name.eq_ignore_ascii_case("quote")).count() == 1);
}

#[test]
fn a_bad_dimlayer_is_refused_and_changes_nothing() {
    let mut s = session_with_layers();
    set(&mut s, "DIMLAYER", json!("QUOTE"));
    for bad in [json!("a/b"), json!("x\ny"), json!("q?"), json!(5), json!("a".repeat(300))] {
        assert!(s.execute("setvar", &json!({ "name": "DIMLAYER", "value": bad })).is_err());
    }
    assert_eq!(s.execute("getvar", &json!({ "name": "DIMLAYER" })).unwrap()["value"], json!("QUOTE"));
}

#[test]
fn a_dimlayer_name_is_kept_as_typed_like_the_layer_it_names() {
    let mut s = session_with_layers();
    // A file can hold a layer " Dims " with its spaces (LAYER no longer makes one), so DIMLAYER
    // must name that very layer.
    s.doc_mut().unwrap().layers.push(cadcraft_engine::doc::Layer::new(" Dims "));
    set(&mut s, "DIMLAYER", json!(" Dims "));
    assert_eq!(s.execute("getvar", &json!({ "name": "DIMLAYER" })).unwrap()["value"], json!(" Dims "));
    let r = s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert_eq!(layer_of(&s, &r), " Dims ", "the existing layer, not a new \"Dims\"");
    assert!(s.doc().unwrap().layer("Dims").is_none());
    // A trailing newline makes the name invalid, as it does for LAYER: refused, nothing changes.
    assert!(s.execute("setvar", &json!({ "name": "DIMLAYER", "value": "Dims\n" })).is_err());
    assert_eq!(s.execute("getvar", &json!({ "name": "DIMLAYER" })).unwrap()["value"], json!(" Dims "));
}

#[test]
fn dimlayer_is_kept_in_the_saved_profile_and_follows_the_user_to_new_drawings() {
    let mut a = session_with_layers();
    a.execute("options", &json!({ "DIMLAYER": "QUOTE" })).unwrap();
    let saved = cadcraft_engine::cmd::options::profile(&a);
    assert_eq!(saved["DIMLAYER"], json!("QUOTE"));

    let mut b = Session::new();
    cadcraft_engine::cmd::options::restore(&mut b, &saved);
    b.execute("new", &json!({ "metric": true })).unwrap();
    let r = b.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert_eq!(layer_of(&b, &r), "QUOTE", "a new drawing in a later run");

    b.execute("options", &json!({ "reset": true })).unwrap();
    assert_eq!(b.settings.dimlayer, "");
}
