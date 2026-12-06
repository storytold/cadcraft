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
    for (what, r) in [("linear", &linear), ("aligned", &aligned), ("diameter", &diameter)] {
        assert_eq!(layer_of(&s, r), "QUOTE", "{what} dimension");
    }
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
fn a_dimension_made_on_the_dimlayer_can_be_undone_with_its_layer_choice() {
    let mut s = session_with_layers();
    set(&mut s, "DIMLAYER", json!("QUOTE"));
    let count = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).count();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    assert_eq!(count(&s), 1);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(count(&s), 0);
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
