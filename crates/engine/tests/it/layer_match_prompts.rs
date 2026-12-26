//! Typed LAYMCUR and LAYMCH ask for what they need (#3677), as LAYFRZ does; their JSON forms never
//! prompt.

use cadcraft_engine::doc::Handle;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::json;

/// A line on layer "A" and one on "0" (the current layer), with nothing selected.
fn two_layers() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "A", "current": true })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 5], [10, 5]] })).unwrap();
    s.set_selection(Vec::new());
    let hs: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    (s, hs[0], hs[1])
}

fn layer_of(s: &Session, h: Handle) -> String {
    s.doc().unwrap().entity(h).unwrap().common.layer.clone()
}

#[test]
fn laymcur_asks_for_an_object() {
    let (mut s, a, _) = two_layers();
    s.start("laymcur").unwrap();
    assert!(s.picking_objects() && s.running.is_some(), "{}", s.prompt_text());
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.running.is_none(), "one pick ends it: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().header.str("CLAYER", "0"), "A");
    assert!(s.selection().is_empty());
}

#[test]
fn laymch_asks_for_objects_then_a_layer() {
    let (mut s, a, zero) = two_layers();
    let undo = s.state().unwrap().undo.len();
    s.start("laymch").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.picking_objects(), "it asks for an object on the layer: {}", s.prompt_text());
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(layer_of(&s, zero), "A");
    assert_eq!(layer_of(&s, a), "A");
    assert!(s.selection().is_empty());
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    s.undo().unwrap();
    assert_eq!(layer_of(&s, zero), "0");
}

#[test]
fn laymch_takes_the_picked_layer_as_it_is_spelled() {
    let (mut s, a, zero) = two_layers();
    s.execute("layer.new", &json!({ "name": "B" })).unwrap();
    s.doc_mut().unwrap().layers.push(cadcraft_engine::doc::Layer::new(" B"));
    s.doc_mut().unwrap().modify_entity(a, |e| e.common.layer = " B".into()).unwrap();
    s.start("laymch").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(layer_of(&s, zero), " B");
}

#[test]
fn laymch_takes_a_layer_by_name_and_a_selection_made_before() {
    let (mut s, a, _) = two_layers();
    s.set_selection(vec![a]);
    s.cmdline("laymch").unwrap();
    // The selection is taken: the first question is the layer. Only a layer of the drawing does,
    // and none an xref brings.
    s.doc_mut().unwrap().layers.push(cadcraft_engine::doc::Layer::new("Site|Walls"));
    for name in ["nosuch", "Site|Walls", "0"] {
        assert_eq!(layer_of(&s, a), "A");
        s.cmdline("n").unwrap();
        assert!(s.prompt_text().contains("layer name"), "{}", s.prompt_text());
        s.cmdline(name).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(layer_of(&s, a), "0");
    assert!(s.doc().unwrap().layer("nosuch").is_none());
}

/// A click on an object at "Enter target layer name" (a point, as the canvas sends it) takes that
/// object's layer, as at the object prompt; a click on nothing says so and asks again.
#[test]
fn laymch_takes_a_click_at_the_layer_name_prompt() {
    let (mut s, _, zero) = two_layers();
    s.start("laymch").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("n").unwrap();
    assert!(s.picking_objects(), "the cursor picks an object here too: {}", s.prompt_text());
    let said = s.log.len();
    s.input(Input::Point(Vec2::new(5.0, 50.0))).unwrap();
    assert!(s.running.is_some() && s.log[said..].iter().any(|l| l.contains("Invalid selection")), "{:?}", &s.log[said..]);
    assert_eq!(layer_of(&s, zero), "0");
    // The line on layer A runs from (0, 0) to (10, 0).
    s.input(Input::Point(Vec2::new(5.0, 0.0))).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(layer_of(&s, zero), "A");
}

#[test]
fn a_laymch_given_no_layer_changes_nothing() {
    for esc in [false, true] {
        let (mut s, _, zero) = two_layers();
        let undo = s.state().unwrap().undo.len();
        s.start("laymch").unwrap();
        s.input(Input::Pick(vec![zero])).unwrap();
        s.input(Input::Enter).unwrap();
        if esc {
            s.cancel()
        } else {
            s.input(Input::Enter).unwrap()
        }
        assert!(s.running.is_none());
        assert_eq!(layer_of(&s, zero), "0");
        assert_eq!(s.state().unwrap().undo.len(), undo);
    }
    // No objects: nothing more is asked.
    let (mut s, ..) = two_layers();
    s.start("laymch").unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    // The JSON forms report what is missing instead of asking.
    for id in ["laymch", "laymcur"] {
        assert!(s.execute(id, &json!({})).is_err(), "{id}");
        assert!(s.running.is_none(), "{id}");
    }
}
