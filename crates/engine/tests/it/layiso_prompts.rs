//! LAYISO started with nothing selected asks for the objects, as the other layer tools do.

use cadcraft_engine::{Input, Session};
use serde_json::json;

#[test]
fn layiso_asks_for_objects_and_isolates_their_layers() {
    let mut s = Session::new();
    for name in ["A", "B", "C"] {
        s.execute("layer.new", &json!({ "name": name, "current": true })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    }
    let lines: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    let undo_before = s.state().unwrap().undo.len();
    s.start("layiso").unwrap();
    assert!(s.prompt_text().contains("Select objects"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![lines[0]])).unwrap();
    s.input(Input::Pick(vec![lines[1]])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none());
    let d = s.doc().unwrap();
    assert_eq!(["A", "B", "C"].map(|n| d.layer(n).unwrap().on), [true, true, false]);
    assert_eq!(s.state().unwrap().undo.len(), undo_before + 1, "one undo step");
}
