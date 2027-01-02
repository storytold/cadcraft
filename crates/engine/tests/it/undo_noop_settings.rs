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

#[test]
fn internal_undo_back_to_start_keeps_redo_clean_state_and_handles() {
    let cases: [(&str, &str, &str); 5] = [
        ("LINE", "LINE 0,0 10,0\n\n", "LINE 0,20 10,20 U\n\n"),
        ("PLINE", "LINE 0,0 10,0\n\n", "PLINE 0,20 10,20 U\n\n"),
        ("LENGTHEN", "LINE 0,0 10,0\n\n", "LENGTHEN DE 5 8,0 U\n\n"),
        ("TEXTEDIT", "TEXT 0,0 5 0 HELLO\n\n", "TEXTEDIT 1,1\nWORLD\nU\n\n"),
        ("OFFSET", "LINE 0,0 10,0\n\n", "OFFSET 5 5,0 M 5,10 U\n\n\n"),
    ];
    for (name, setup, noop) in cases {
        // Part 1: preserves REDO and records no phantom undo step.
        let mut s = Session::new();
        if name == "OFFSET" {
            s.execute("setvar", &json!({"name": "OFFSETDIST", "value": 5.0})).unwrap();
        }
        s.script(setup).unwrap();
        s.script("CIRCLE 50,50 5\nU\n").unwrap();
        let depth = s.state().unwrap().undo.len();
        let next_before = s.doc().unwrap().next_handle();
        s.script(noop).unwrap();
        assert!(s.running.is_none(), "{name} stayed running: {}", s.prompt_text());
        assert_eq!(s.state().unwrap().undo.len(), depth, "{name} added a phantom undo step");
        if matches!(name, "LINE" | "PLINE") {
            assert!(s.doc().unwrap().next_handle() > next_before, "{name} must not reuse the undone handle");
        }
        let redone = s.redo().unwrap();
        assert!(redone.is_some(), "{name} wiped REDO");
        assert_eq!(s.doc().unwrap().model.len(), 2, "{name} REDO should restore the circle");

        // Part 2: leaves a clean drawing clean (dirty == false).
        let mut s = Session::new();
        if name == "OFFSET" {
            s.execute("setvar", &json!({"name": "OFFSETDIST", "value": 5.0})).unwrap();
        }
        s.script(setup).unwrap();
        {
            let st = s.state_mut().unwrap();
            st.saved = st.doc.clone();
        }
        assert!(!s.state().unwrap().is_dirty(), "{name} setup must be clean");
        s.script(noop).unwrap();
        assert!(!s.state().unwrap().is_dirty(), "{name} marked a clean drawing dirty");
    }
}
