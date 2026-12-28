//! LAYERP undoes the last change of layer settings, whoever made it: the Layer Properties Manager
//! (`layer.set`), a restored layer state or -LAYER, where the whole session is one change.

use cadcraft_color::Color;
use cadcraft_engine::Session;
use serde_json::json;

/// Layers A, B and C, with LAYOFF having turned C off.
fn drawing() -> Session {
    let mut s = Session::new();
    for name in ["A", "B", "C"] {
        s.execute("layer.new", &json!({ "name": name, "color": 1 })).unwrap();
    }
    s.execute("layer.current", &json!({ "name": "C" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    let line = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    s.execute("layoff", &json!({ "handles": [line] })).unwrap();
    s
}

/// The color of layer `name` and whether it is on.
fn look(s: &Session, name: &str) -> (Color, bool) {
    let l = s.doc().unwrap().layer(name).unwrap();
    (l.color, l.on)
}

const RED: Color = Color::Index(1);
const GREEN: Color = Color::Index(3);

#[test]
fn a_palette_change_is_undone_without_the_layer_tool_before_it() {
    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "A", "color": 3 })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(look(&s, "A"), (RED, true));
    assert_eq!(look(&s, "C"), (RED, false), "LAYOFF stays: it is the change before");
}

#[test]
fn an_edit_of_several_layers_is_one_change() {
    let mut s = drawing();
    s.execute("layer.setmany", &json!({ "names": ["A", "B"], "properties": { "color": 3 } })).unwrap();
    assert_eq!((look(&s, "A"), look(&s, "B")), ((GREEN, true), (GREEN, true)));
    // Nothing changes the second time, so LAYERP still undoes the first edit.
    s.execute("layer.setmany", &json!({ "names": ["A", "B"], "properties": { "color": 3 } })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!((look(&s, "A"), look(&s, "B")), ((RED, true), (RED, true)));
    assert_eq!(look(&s, "C"), (RED, false), "LAYOFF stays: it is the change before");
}

#[test]
fn a_new_name_is_no_change_of_its_own() {
    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "A", "color": 3 })).unwrap();
    s.execute("layer.set", &json!({ "name": "A", "newName": "A2" })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(look(&s, "A2"), (RED, true), "the color goes back, the name stays");

    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "A", "newName": "A2", "color": 3 })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(look(&s, "A2"), (RED, true), "both in one call");
    assert_eq!(look(&s, "C"), (RED, false));
}

#[test]
fn a_layer_renamed_to_defpoints_is_no_change_either() {
    let mut s = drawing();
    s.doc_mut().unwrap().layers.retain(|l| l.name != "Defpoints");
    s.execute("layer.set", &json!({ "name": "A", "color": 3 })).unwrap();
    s.execute("layer.set", &json!({ "name": "B", "newName": "Defpoints" })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(look(&s, "A"), (RED, true));
}

#[test]
fn another_current_layer_is_no_change_unless_it_was_frozen() {
    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "A", "color": 3 })).unwrap();
    s.execute("layer.current", &json!({ "name": "B" })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(look(&s, "A"), (RED, true), "the color goes back");
    assert_eq!(s.doc().unwrap().header.str("CLAYER", "0"), "B", "B stays current");

    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "B", "frozen": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "A", "color": 3 })).unwrap();
    s.execute("layer.current", &json!({ "name": "B" })).unwrap();
    // LAYERP doesn't freeze the current layer, so another one is current first.
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert!(s.doc().unwrap().layer("B").unwrap().frozen, "the thaw is the last change");
    assert_eq!(look(&s, "A"), (GREEN, true));
}

#[test]
fn a_restored_layer_state_is_one_change_and_one_already_applied_is_none() {
    let mut s = drawing();
    s.execute("layerstate.save", &json!({ "name": "S" })).unwrap();
    s.execute("layer.set", &json!({ "name": "A", "color": 3 })).unwrap();
    s.execute("layer.set", &json!({ "name": "B", "on": false })).unwrap();
    s.execute("layerstate.restore", &json!({ "name": "S" })).unwrap();
    // Nothing changes the second time, so LAYERP still undoes the first restore.
    s.execute("layerstate.restore", &json!({ "name": "S" })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!((look(&s, "A"), look(&s, "B")), ((GREEN, true), (RED, false)));
}

#[test]
fn a_layer_session_is_one_change() {
    let mut s = drawing();
    s.execute("layerstate.save", &json!({ "name": "S" })).unwrap();
    s.execute("layer.set", &json!({ "name": "B", "color": 3 })).unwrap();
    // Two layers in one answer, a layer made current, a restored state and a new name.
    s.script("-LAYER\nOFF\nA,B\nSet\nB\nstAte\nRestore\nS\n\nLOck\nA\nRename\nA\nA2\n\n").unwrap();
    let d = s.doc().unwrap();
    assert!(d.layer("A2").unwrap().locked && look(&s, "B") == (RED, true), "the session did its work");
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!((look(&s, "A2"), look(&s, "B")), ((RED, true), (GREEN, true)));
    assert!(!s.doc().unwrap().layer("A2").unwrap().locked);
    assert_eq!(look(&s, "C"), (RED, false));
}

#[test]
fn a_layer_thawed_to_be_current_in_a_session_is_frozen_again() {
    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "B", "frozen": true })).unwrap();
    s.script("-LAYER\nSet\nB\nSet\n0\n\n").unwrap();
    assert!(!s.doc().unwrap().layer("B").unwrap().frozen, "making it current thaws it");
    s.execute("layerp", &json!({})).unwrap();
    assert!(s.doc().unwrap().layer("B").unwrap().frozen);
}

#[test]
fn the_vplayer_default_of_several_layers_is_one_change() {
    let mut s = drawing();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let new_frozen = |s: &Session| ["A", "B"].map(|n| s.doc().unwrap().layer(n).unwrap().vp_freeze_new);
    s.script("VPLAYER\nVpvisdflt\nA,B\nFrozen\n\n").unwrap();
    assert_eq!(new_frozen(&s), [true, true]);
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(new_frozen(&s), [false, false]);
}

#[test]
fn layuniso_is_a_change_and_a_second_one_is_none() {
    let mut s = drawing();
    s.execute("layer.set", &json!({ "name": "A", "on": true })).unwrap();
    s.execute("layer.current", &json!({ "name": "B" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.set_selection(vec![h]);
    s.execute("layiso", &json!({})).unwrap();
    assert!(!look(&s, "A").1);
    s.execute("layuniso", &json!({})).unwrap();
    s.execute("layuniso", &json!({})).unwrap();
    assert!(look(&s, "A").1);
    s.execute("layerp", &json!({})).unwrap();
    assert!(!look(&s, "A").1, "LAYERP isolates again");
    s.execute("layuniso", &json!({})).unwrap();
    assert!(look(&s, "A").1, "and LAYUNISO still ends it");
}
