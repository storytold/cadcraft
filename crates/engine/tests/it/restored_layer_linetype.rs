//! Restoring layers never puts one on a linetype the drawing no longer has.

use cadcraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// Layer Walls was off, red and dashed when a layer state, a view and LAYERP's copy kept it. It is on
/// and continuous now, and the linetype is gone (as after PURGE or a detached xref).
fn drawing() -> Session {
    let mut s = Session::new();
    run(&mut s, "linetype", json!({ "load": "DASHED" }));
    run(&mut s, "layer.new", json!({ "name": "Walls", "color": 1, "linetype": "DASHED", "on": false }));
    run(&mut s, "layerstate.save", json!({ "name": "Plan" }));
    run(&mut s, "view", json!({ "option": "save", "name": "Front", "layerSnapshot": true }));
    run(&mut s, "layer.set", json!({ "name": "Walls", "color": 3, "linetype": "Continuous", "on": true }));
    s.doc_mut().unwrap().linetypes.retain(|t| t.name != "DASHED");
    s
}

#[test]
fn a_restored_layer_keeps_its_linetype_when_the_saved_one_is_gone() {
    for (id, params) in
        [("layerp", json!({})), ("layerstate.restore", json!({ "name": "Plan" })), ("view", json!({ "option": "restore", "name": "Front" }))]
    {
        let mut s = drawing();
        run(&mut s, id, params);
        let d = s.doc().unwrap();
        let l = d.layer("Walls").unwrap();
        assert!(!l.on && l.color == cadcraft_color::Color::Index(1), "{id} restores the rest");
        assert_eq!(l.linetype, "Continuous", "{id}");
        assert!(cadcraft_engine::cmd::layer_state_is_applied(d, &d.layer_states[0]), "{id}: the state shows as applied");
    }
}

/// PURGE right after the layer was changed, then LAYERP: nothing for AUDIT to find.
#[test]
fn layerp_after_purge_leaves_no_missing_linetype() {
    let mut s = Session::new();
    run(&mut s, "linetype", json!({ "load": "DASHED" }));
    run(&mut s, "layer.new", json!({ "name": "Walls", "linetype": "DASHED" }));
    run(&mut s, "layer.set", json!({ "name": "Walls", "linetype": "Continuous" }));
    run(&mut s, "layer.current", json!({ "name": "Walls" }));
    run(&mut s, "purge", json!({ "type": "linetypes", "names": "DASHED" }));
    run(&mut s, "layerp", json!({}));
    let d = s.doc().unwrap();
    assert!(d.linetype(&d.layer("Walls").unwrap().linetype).is_some());
}

/// Each restore says which layers kept their linetype, and says nothing while the drawing still has
/// the saved one. In a drawing with many such layers it counts them all and names only some.
#[test]
fn a_restore_says_which_layers_kept_their_linetype() {
    let restores =
        [("layerp", json!({})), ("layerstate.restore", json!({ "name": "Plan" })), ("view", json!({ "option": "restore", "name": "Front" }))];
    for (id, params) in restores {
        let mut s = many_layers();
        let quiet = s.execute(id, &params).unwrap();
        assert!(quiet["linetypesKept"].is_null() && !quiet.to_string().contains("linetype"), "{id}: {quiet}");

        let mut s = many_layers();
        s.doc_mut().unwrap().linetypes.retain(|t| t.name != "DASHED");
        let told = s.execute(id, &params).unwrap();
        let (kept, message) = (&told["linetypesKept"], told["message"].as_str().unwrap());
        assert_eq!(kept["count"], 40, "{id}");
        let named = kept["layers"].as_array().unwrap();
        assert!(!named.is_empty() && named.len() < 40, "{id}: {kept}");
        assert!(named.iter().all(|n| message.contains(n.as_str().unwrap())) && message.contains("40 layers"), "{id}: {message}");
    }

    // Typed: the prompts of -LAYER say it too.
    let mut s = many_layers();
    s.doc_mut().unwrap().linetypes.retain(|t| t.name != "DASHED");
    let before = s.log.len();
    for line in ["-layer", "a", "r", "Plan"] {
        s.cmdline(line).unwrap();
    }
    assert!(s.log[before..].iter().any(|l| l.contains("40 layers")), "{:?}", &s.log[before..]);
}

/// Forty dashed layers kept by a layer state, a view and LAYERP's copy, all continuous now.
fn many_layers() -> Session {
    let mut s = Session::new();
    run(&mut s, "linetype", json!({ "load": "DASHED" }));
    for i in 0..40 {
        run(&mut s, "layer.new", json!({ "name": format!("W{i}"), "linetype": "DASHED" }));
    }
    run(&mut s, "layerstate.save", json!({ "name": "Plan" }));
    run(&mut s, "view", json!({ "option": "save", "name": "Front", "layerSnapshot": true }));
    // One command, so that LAYERP's copy has them all dashed.
    for line in ["-layer", "l", "Continuous", "W*", ""] {
        s.cmdline(line).unwrap();
    }
    s
}
