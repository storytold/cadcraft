//! Repeating a drawing setting must not consume the previous edit's Undo step.

use cadcraft_engine::Session;
use serde_json::{Value, json};

fn check_undo(s: &mut Session, cmd: &str, changed: Value, unchanged: Value) {
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute(cmd, &changed).unwrap();
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().model.iter().count(), 1, "undoing a real {cmd} change must leave the line");

    s.execute(cmd, &unchanged).unwrap();
    s.undo().unwrap();
    assert!(s.doc().unwrap().model.is_empty(), "a no-op {cmd} must not consume the line's undo step");
}

#[test]
fn repeating_point_style_keeps_the_previous_undo_step() {
    let mut s = Session::new();
    check_undo(&mut s, "ddptype", json!({"pdmode": 3, "pdsize": 2.0}), json!({"pdmode": 0, "pdsize": 0.0}));
}

#[test]
fn repeating_layer_properties_keeps_the_previous_undo_step() {
    let mut s = Session::new();
    check_undo(&mut s, "layer.set", json!({"name": "0", "color": 3, "locked": true}), json!({"name": "0", "color": 7, "locked": false}));
}

#[test]
fn repeating_the_exact_layer_name_keeps_the_previous_undo_step() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({"name": "Guide"})).unwrap();
    check_undo(&mut s, "layer.set", json!({"name": "Guide", "newName": "Other"}), json!({"name": "Guide", "newName": "Guide"}));
}

#[test]
fn changing_only_layer_name_case_is_undoable() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({"name": "Guide"})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("layer.set", &json!({"name": "Guide", "newName": "GUIDE"})).unwrap();
    assert_eq!(s.doc().unwrap().layer("Guide").unwrap().name, "GUIDE");
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().layer("Guide").unwrap().name, "Guide");
    assert_eq!(s.doc().unwrap().model.iter().count(), 1);
}

#[test]
fn repeating_the_current_layer_keeps_the_previous_undo_step() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({"name": "Other", "current": false})).unwrap();
    check_undo(&mut s, "layer.current", json!({"name": "Other"}), json!({"name": "0"}));
}
