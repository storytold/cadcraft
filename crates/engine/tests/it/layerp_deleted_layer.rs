//! LAYERP and LAYUNISO leave a new layer alone when a deleted one had its name.

use cadcraft_color::Color;
use cadcraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// Red layer A, off and not plotted, then changed by the Layer Properties Manager.
fn drawing() -> Session {
    let mut s = Session::new();
    run(&mut s, "layer.new", json!({ "name": "B" }));
    run(&mut s, "layer.new", json!({ "name": "A", "color": 1, "plot": false, "on": false }));
    run(&mut s, "layer.set", json!({ "name": "A", "color": 3, "plot": true, "on": true }));
    s
}

/// Name, color, on and plot of the layer called `name` in any case.
fn look(s: &Session, name: &str) -> (String, Color, bool, bool) {
    let l = s.doc().unwrap().layer(name).unwrap();
    (l.name.clone(), l.color, l.on, l.plot)
}

fn untouched() -> (String, Color, bool, bool) {
    ("a".into(), Color::Index(5), true, true)
}

/// A new layer `a` after `delete` took A away: LAYERP must not make it A again.
fn new_layer_stays(delete: impl Fn(&mut Session)) {
    let mut s = drawing();
    delete(&mut s);
    assert!(s.doc().unwrap().layer("A").is_none());
    run(&mut s, "layer.new", json!({ "name": "a", "color": 5 }));
    let _ = s.execute("layerp", &json!({}));
    assert_eq!(look(&s, "a"), untouched());
}

#[test]
fn a_new_layer_does_not_get_the_settings_of_a_deleted_one() {
    new_layer_stays(|s| run(s, "layer.delete", json!({ "name": "A" })));
    new_layer_stays(|s| run(s, "purge", json!({ "type": "layers", "names": "A" })));
    new_layer_stays(|s| {
        s.script("-PURGE LA A Y\nY\n").unwrap();
    });
    new_layer_stays(|s| run(s, "laydel", json!({ "names": ["A"] })));
    new_layer_stays(|s| run(s, "laymrg", json!({ "from": ["A"], "to": "B" })));
}

#[test]
fn a_layer_renamed_to_the_deleted_name_keeps_its_own_settings() {
    let mut s = drawing();
    run(&mut s, "layer.delete", json!({ "name": "A" }));
    run(&mut s, "layer.new", json!({ "name": "C", "color": 5 }));
    run(&mut s, "layer.set", json!({ "name": "C", "newName": "a" }));
    let _ = s.execute("layerp", &json!({}));
    assert_eq!(look(&s, "a"), untouched());
}

#[test]
fn undoing_the_deletion_brings_back_what_layerp_restores() {
    for (id, p) in [("layer.delete", json!({ "name": "A" })), ("purge", json!({ "type": "layers", "names": "A" }))] {
        let mut s = drawing();
        run(&mut s, id, p);
        run(&mut s, "undo", json!({}));
        run(&mut s, "layerp", json!({}));
        assert_eq!(look(&s, "A"), ("A".into(), Color::Index(1), false, false), "{id}");
    }
}

#[test]
fn layuniso_does_not_turn_on_a_new_layer_with_the_name_of_a_deleted_one() {
    let mut s = Session::new();
    for name in ["A", "B"] {
        run(&mut s, "layer.new", json!({ "name": name }));
    }
    run(&mut s, "layer.current", json!({ "name": "B" }));
    run(&mut s, "line", json!({ "points": [[0, 0], [10, 0]] }));
    let line = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    run(&mut s, "layiso", json!({ "handles": [line], "off": true }));
    assert!(!look(&s, "A").2, "isolated");
    run(&mut s, "layer.delete", json!({ "name": "A" }));
    run(&mut s, "layer.new", json!({ "name": "a", "color": 5, "on": false }));
    run(&mut s, "layuniso", json!({}));
    assert_eq!(look(&s, "a"), ("a".into(), Color::Index(5), false, true));
}
