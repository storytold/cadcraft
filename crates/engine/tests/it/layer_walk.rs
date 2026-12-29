//! LAYWALK shows chosen layers in the drawing area and leaves the drawing alone until it is told
//! to keep them.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, Layer};
use serde_json::json;

/// Layers A-WALL (two lines), A-DOOR (one line, frozen), B-TEXT (off, with nothing on it) and 0
/// (one line), with A-WALL current.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
    for (name, n) in [("A-DOOR", 1), ("B-TEXT", 0), ("A-WALL", 2)] {
        s.execute("layer.new", &json!({ "name": name, "current": true })).unwrap();
        for i in 0..n {
            s.execute("line", &json!({ "points": [[0, i + 1], [1, i + 1]] })).unwrap();
        }
    }
    s.execute("layer.set", &json!({ "name": "A-DOOR", "frozen": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "B-TEXT", "on": false })).unwrap();
    s
}

fn visible(d: &Drawing) -> Vec<String> {
    let mut v: Vec<String> = d.layers.iter().filter(|l| l.on && !l.frozen && l.name != "Defpoints").map(|l| l.name.clone()).collect();
    v.sort();
    v
}

fn shown(s: &Session) -> Vec<String> {
    visible(&s.shown_doc().unwrap())
}

fn doc(s: &Session) -> Arc<Drawing> {
    s.state().unwrap().doc.clone()
}

#[test]
fn walking_shows_layers_and_leaving_changes_nothing() {
    let mut s = session();
    let before = doc(&s);
    let undo = s.state().unwrap().undo.len();
    for end in ["", "X"] {
        s.cmdline("LAYWALK").unwrap();
        assert_eq!(shown(&s), visible(&before), "the drawing as it is until a layer is chosen");
        // A name in any case, a frozen layer, a pattern, a list.
        for (typed, want) in
            [("a-wall", vec!["A-WALL"]), ("A-DOOR", vec!["A-DOOR"]), ("a-*", vec!["A-DOOR", "A-WALL"]), ("0,B-TEXT", vec!["0", "B-TEXT"])]
        {
            s.cmdline(typed).unwrap();
            assert_eq!(shown(&s), want, "{typed}");
            // What a save or an autosave writes meanwhile.
            assert!(Arc::ptr_eq(&doc(&s), &before), "{typed}: the drawing itself is as it was");
        }
        s.cmdline(end).unwrap();
        assert!(s.running.is_none(), "{end:?} ends it");
        assert_eq!(shown(&s), visible(&before));
    }
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("0").unwrap();
    s.cancel();
    assert!(s.running.is_none());
    assert_eq!(shown(&s), visible(&before));
    assert!(Arc::ptr_eq(&doc(&s), &before));
    assert_eq!(s.state().unwrap().undo.len(), undo, "looking is no undo step");
}

#[test]
fn next_and_previous_go_through_the_layers_by_name() {
    let mut s = session();
    s.cmdline("LAYWALK").unwrap();
    let mut seen = Vec::new();
    for _ in 0..doc(&s).layers.len() {
        s.cmdline("N").unwrap();
        let mut now: Vec<String> = s.shown_doc().unwrap().layers.iter().filter(|l| l.on && !l.frozen).map(|l| l.name.clone()).collect();
        assert_eq!(now.len(), 1, "one layer at a time");
        seen.append(&mut now);
    }
    let mut sorted = seen.clone();
    sorted.sort_by_key(|n| n.to_lowercase());
    sorted.dedup();
    assert_eq!(seen, sorted, "each layer once, by name");
    s.cmdline("N").unwrap();
    assert_eq!(shown(&s), ["0"], "past the last comes the first");
    s.cmdline("R").unwrap();
    s.cmdline("R").unwrap();
    s.cmdline("N").unwrap();
    s.cmdline("N").unwrap();
    assert_eq!(shown(&s), ["0"], "Previous goes back the way Next came");
}

#[test]
fn a_held_layer_stays_in_view_and_is_stepped_over() {
    let mut s = session();
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("H").unwrap();
    assert!(s.running.is_some(), "nothing chosen to hold: it asks again");
    s.cmdline("A-WALL").unwrap();
    s.cmdline("H").unwrap();
    s.cmdline("0").unwrap();
    assert_eq!(shown(&s), ["0", "A-WALL"]);
    for _ in 0..doc(&s).layers.len() {
        s.cmdline("N").unwrap();
        let now = s.shown_doc().unwrap();
        assert!(now.layer("A-WALL").unwrap().on);
        assert!(now.layers.iter().filter(|l| l.on && !l.frozen).count() > 1, "the held layer is not a step of its own");
    }
    // Hold again lets it go.
    s.cmdline("A-WALL").unwrap();
    s.cmdline("H").unwrap();
    s.cmdline("0").unwrap();
    assert_eq!(shown(&s), ["0"]);
}

/// The layer just held is where Next and Previous go on from.
#[test]
fn stepping_goes_on_from_a_layer_that_is_held() {
    for (key, want) in [("N", "A-WALL"), ("R", "0")] {
        let mut s = session();
        for typed in ["LAYWALK", "A-DOOR", "H", key] {
            s.cmdline(typed).unwrap();
        }
        let mut both = ["A-DOOR", want];
        both.sort_unstable();
        assert_eq!(shown(&s), both, "{key}");
    }
    // With one layer left to step to it stays there, and with none it says so.
    let mut s = session();
    for typed in ["LAYWALK", "A-*,B-*,Defpoints", "H", "N", "N"] {
        s.cmdline(typed).unwrap();
    }
    assert_eq!(shown(&s), ["0", "A-DOOR", "A-WALL", "B-TEXT"]);
    s.cmdline("H").unwrap();
    s.cmdline("N").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Every layer is held")), "{:?}", s.log);
}

#[test]
fn all_shows_every_layer() {
    let mut s = session();
    let before = doc(&s);
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("0").unwrap();
    s.cmdline("A").unwrap();
    assert!(s.shown_doc().unwrap().layers.iter().all(|l| l.on && !l.frozen), "also those off or frozen");
    assert!(Arc::ptr_eq(&doc(&s), &before));
}

/// What Keep takes out of view is no longer selected, so the next command doesn't change it unseen.
#[test]
fn keep_leaves_nothing_hidden_selected() {
    for typed in [false, true] {
        let mut s = session();
        let wall = doc(&s).model.iter().find(|e| e.common.layer == "A-WALL").unwrap().handle;
        s.set_selection(vec![wall]);
        if typed {
            for t in ["LAYWALK", "0", "K"] {
                s.cmdline(t).unwrap();
            }
        } else {
            s.execute("laywalk", &json!({ "layers": ["0"] })).unwrap();
        }
        let _ = s.execute("erase", &json!({}));
        assert!(doc(&s).entity(wall).is_some(), "typed: {typed}");
    }
}

/// Nor does Keep leave one selected when it changes no layer, and a name it refuses leaves it so.
#[test]
fn keep_that_changes_no_layer_clears_the_selection_too() {
    for typed in [false, true] {
        let mut s = session();
        s.execute("laywalk", &json!({ "layers": ["0"] })).unwrap();
        let wall = doc(&s).model.iter().find(|e| e.common.layer == "A-WALL").unwrap().handle;
        s.set_selection(vec![wall]);
        let before = doc(&s);
        assert!(s.execute("laywalk", &json!({ "layers": ["NOPE"] })).is_err());
        assert_eq!(s.selection(), [wall]);
        if typed {
            for t in ["LAYWALK", "0", "K"] {
                s.cmdline(t).unwrap();
            }
        } else {
            let r = s.execute("laywalk", &json!({ "layers": ["0"] })).unwrap();
            assert_eq!(r["changed"], false);
        }
        assert!(Arc::ptr_eq(&doc(&s), &before), "typed: {typed}");
        let _ = s.execute("erase", &json!({}));
        assert!(doc(&s).entity(wall).is_some(), "typed: {typed}");
    }
}

/// Objects drawn next should plot: a layer that doesn't only becomes current when no other is kept.
#[test]
fn keep_makes_a_layer_that_plots_current() {
    let mut s = session();
    s.execute("layer.new", &json!({ "name": "WALLS" })).unwrap();
    s.execute("laywalk", &json!({ "layers": ["Defpoints", "WALLS"] })).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "WALLS");
    s.execute("laywalk", &json!({ "layers": ["Defpoints"] })).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "Defpoints");
}

#[test]
fn a_name_no_layer_has_is_refused_and_the_view_stays() {
    let mut s = session();
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("A-WALL").unwrap();
    s.cmdline("0,NOPE").unwrap();
    assert!(s.log.iter().any(|l| l.contains("NOPE")));
    assert_eq!(shown(&s), ["A-WALL"], "not half of the list");
    assert!(s.running.is_some());
}

#[test]
fn picking_objects_chooses_their_layers_from_the_whole_drawing() {
    let mut s = session();
    let wall = doc(&s).model.iter().find(|e| e.common.layer == "A-WALL").unwrap().handle;
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("0").unwrap();
    s.cmdline("P").unwrap();
    assert_eq!(shown(&s), ["0", "A-WALL"], "objects are picked in the drawing as it is");
    s.input(cadcraft_engine::Input::Pick(vec![wall])).unwrap();
    s.cmdline("").unwrap();
    assert_eq!(shown(&s), ["A-WALL"]);
    assert!(s.selection().is_empty(), "the pick only names a layer");
    // Enter without a pick goes back to what was on show.
    s.cmdline("P").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(shown(&s), ["A-WALL"]);
}

#[test]
fn keep_leaves_the_layers_on_as_one_step() {
    let mut s = session();
    let before = visible(&doc(&s));
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("K").unwrap();
    assert!(s.running.is_some(), "nothing chosen yet to keep");
    s.cmdline("A-DOOR,0").unwrap();
    s.cmdline("K").unwrap();
    assert!(s.running.is_none());
    let d = doc(&s);
    assert_eq!(visible(&d), ["0", "A-DOOR"], "a frozen layer that is kept is thawed");
    let current = d.header.str("CLAYER", "0");
    assert!(d.layer(&current).unwrap().on, "the current layer went off, so a layer that is on took over: {current}");
    s.undo().unwrap();
    assert_eq!(visible(&doc(&s)), before);
    s.redo().unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(visible(&doc(&s)), before, "Previous Layer brings them back too");
}

/// A layer that is on but frozen is out of view now, and has to stay out when it is thawed later.
#[test]
fn keep_turns_off_frozen_layers_too() {
    let mut s = session();
    s.execute("laywalk", &json!({ "layers": ["0"] })).unwrap();
    assert!(doc(&s).layer("A-DOOR").is_some_and(|l| l.frozen && !l.on));
    s.execute("layer.set", &json!({ "name": "A-DOOR", "frozen": false })).unwrap();
    assert_eq!(visible(&doc(&s)), ["0"]);
}

/// Keep thaws a frozen layer and makes it current. The current layer can't be frozen, so
/// Previous Layer has to bring the current layer back as well.
#[test]
fn previous_layer_freezes_a_kept_layer_again() {
    let mut s = session();
    let before = doc(&s);
    s.execute("laywalk", &json!({ "layers": ["A-DOOR"] })).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "A-DOOR");
    // The layer that was current may have another name by then.
    s.execute("layer.set", &json!({ "name": "A-WALL", "newName": "A-WALL2" })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert!(doc(&s).layer("A-DOOR").unwrap().frozen);
    assert_eq!(doc(&s).header.str("CLAYER", ""), "A-WALL2");
    assert_eq!(visible(&doc(&s)).len(), visible(&before).len());
}

/// Nor may Previous Layer leave a layer current that it turns off again.
#[test]
fn previous_layer_turns_a_kept_layer_off_again() {
    let mut s = session();
    let before = visible(&doc(&s));
    s.execute("laywalk", &json!({ "layers": ["B-TEXT"] })).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "B-TEXT");
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(visible(&doc(&s)), before);
    assert_eq!(doc(&s).header.str("CLAYER", ""), "A-WALL");

    // With no such layer any more, the current one stays on rather than take objects out of view.
    s.execute("layer.new", &json!({ "name": "TEMP", "current": true })).unwrap();
    s.execute("laywalk", &json!({ "layers": ["B-TEXT"] })).unwrap();
    s.execute("layer.delete", &json!({ "name": "TEMP" })).unwrap();
    let r = s.execute("layerp", &json!({})).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "B-TEXT");
    assert!(doc(&s).layer("B-TEXT").unwrap().visible() && r["message"].as_str().unwrap().contains("B-TEXT"), "{r}");
}

/// A layer made later under the name of the one that was current is another layer: Previous Layer
/// doesn't go to it, as it may be off.
#[test]
fn previous_layer_does_not_go_to_a_new_layer_of_the_old_current_name() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "X", "current": true })).unwrap();
    s.execute("layer.new", &json!({ "name": "B" })).unwrap();
    s.execute("layer.set", &json!({ "name": "B", "on": false })).unwrap();
    s.execute("laywalk", &json!({ "layers": ["B"] })).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "B");
    // Deleted, and made again; or renamed from another layer.
    s.execute("layer.delete", &json!({ "name": "X" })).unwrap();
    s.execute("layer.new", &json!({ "name": "Y" })).unwrap();
    s.execute("layer.set", &json!({ "name": "Y", "newName": "X", "on": false })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    let d = doc(&s);
    assert_eq!(d.header.str("CLAYER", ""), "B");
    assert!(d.layer("B").unwrap().visible());
}

/// A layer a program deletes while the walk waits is no longer chosen or held, and one made later
/// under its name is another layer: Keep leaves it as it comes.
#[test]
fn a_layer_made_again_under_a_chosen_name_is_not_chosen() {
    for held in [false, true] {
        let mut s = session();
        s.cmdline("LAYWALK").unwrap();
        s.cmdline("B-TEXT").unwrap();
        if held {
            s.cmdline("H").unwrap();
            s.cmdline("0").unwrap();
        } else {
            s.cmdline("0,B-TEXT").unwrap();
        }
        s.execute("layer.delete", &json!({ "name": "B-TEXT" })).unwrap();
        s.execute("layer.new", &json!({ "name": "B-TEXT" })).unwrap();
        assert_eq!(shown(&s), ["0"], "held: {held}");
        s.cmdline("K").unwrap();
        assert_eq!(visible(&doc(&s)), ["0"], "held: {held}");
        assert!(!doc(&s).layer("B-TEXT").unwrap().on, "held: {held}");
    }
}

/// A program's edit while a transparent command has the walk waiting is not the walk's: Keep after
/// it is one undo step of its own.
#[test]
fn an_edit_while_a_transparent_command_runs_is_not_the_walks() {
    let mut s = session();
    let undo = s.state().unwrap().undo.len();
    let on = visible(&doc(&s)).len();
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("'ZOOM").unwrap();
    s.execute("layer.new", &json!({ "name": "C-NEW" })).unwrap();
    for t in ["W", "-5,-5", "15,15"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("laywalk"));
    s.cmdline("0").unwrap();
    s.cmdline("K").unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo + 2);
    s.undo().unwrap();
    assert_eq!(visible(&doc(&s)).len(), on + 1);
    assert!(doc(&s).layer("C-NEW").is_some());
}

/// Previous Layer keeps the current layer in view when it is the layer that was current and was off
/// before Keep turned it on.
#[test]
fn previous_layer_keeps_a_current_layer_that_was_off_in_view() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "X", "current": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "X", "on": false })).unwrap();
    s.execute("laywalk", &json!({ "layers": ["X"] })).unwrap();
    assert!(doc(&s).layer("X").unwrap().visible());
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "X");
    assert!(doc(&s).layer("X").unwrap().visible());
}

/// Only after a Keep does Previous Layer keep the current layer on: after another command that turns
/// it on, it puts it back off as it was saved, and a Keep after that keeps it on again.
#[test]
fn previous_layer_after_another_command_puts_a_current_layer_back_off() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "X", "current": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "X", "on": false })).unwrap();
    s.execute("layer.set", &json!({ "name": "X", "on": true })).unwrap();
    let r = s.execute("layerp", &json!({})).unwrap();
    assert_eq!(doc(&s).header.str("CLAYER", ""), "X");
    assert!(!doc(&s).layer("X").unwrap().on);
    assert_eq!(r["message"], "Restored previous layer states.");
    s.execute("laywalk", &json!({ "layers": ["X"] })).unwrap();
    assert!(doc(&s).layer("X").unwrap().visible());
    s.execute("layerp", &json!({})).unwrap();
    assert!(doc(&s).layer("X").unwrap().visible());
    // A command after the Keep saves the copy again, without the Keep's mark.
    s.execute("layer.set", &json!({ "name": "X", "on": false })).unwrap();
    s.execute("layer.set", &json!({ "name": "X", "on": true })).unwrap();
    s.execute("layerp", &json!({})).unwrap();
    assert!(!doc(&s).layer("X").unwrap().on);
}

/// A current layer that is off before and after the change LAYERP takes back stays off: only the
/// layer that was changed comes back.
#[test]
fn previous_layer_leaves_a_current_layer_that_is_off_off() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "X", "current": true })).unwrap();
    s.execute("layer.new", &json!({ "name": "Y" })).unwrap();
    s.execute("layer.set", &json!({ "name": "X", "on": false })).unwrap();
    s.execute("layer.set", &json!({ "name": "Y", "on": false })).unwrap();
    let r = s.execute("layerp", &json!({})).unwrap();
    let d = doc(&s);
    assert!(d.layer("Y").unwrap().on);
    assert_eq!(d.header.str("CLAYER", ""), "X");
    assert!(!d.layer("X").unwrap().on);
    assert_eq!(r["message"], "Restored previous layer states.");
}

/// A name can start with a space; typed after a comma, a space is only between names.
#[test]
fn a_name_is_looked_up_as_it_is_first() {
    let mut s = session();
    s.execute("layer.new", &json!({ "name": "X" })).unwrap();
    s.doc_mut().unwrap().layer_mut("X").unwrap().name = " A-WALL".into();
    s.cmdline("-LAYWALK").unwrap();
    s.cmdline("\" A-WALL\"").unwrap();
    assert_eq!(shown(&s), [" A-WALL"]);
    s.cancel();
    s.execute("laywalk", &json!({ "layers": [" a-wall"] })).unwrap();
    assert_eq!(visible(&doc(&s)), [" A-WALL"]);
    s.execute("laywalk", &json!({ "layers": "0, B-TEXT" })).unwrap();
    assert_eq!(visible(&doc(&s)), ["0", "B-TEXT"]);
}

/// Two layers whose names differ only in the case of a letter outside ASCII are two layers.
#[test]
fn names_are_told_apart_as_the_drawing_does() {
    let mut s = session();
    for name in ["Ä", "ä"] {
        // `layer.new` refuses the second, but a file can hold both.
        s.doc_mut().unwrap().layers.push(Layer::new(name));
        s.execute("layer.current", &json!({ "name": name })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
    }
    let r = s.execute("laywalk", &json!({})).unwrap();
    assert!(r["layers"].as_array().unwrap().iter().filter(|l| l["name"] == "Ä" || l["name"] == "ä").all(|l| l["objects"] == 1), "{r}");
    s.execute("laywalk", &json!({ "layers": "Ä" })).unwrap();
    assert_eq!(visible(&doc(&s)), ["Ä"]);
}

#[test]
fn the_json_form_lists_and_keeps() {
    let mut s = session();
    let before = doc(&s);
    let r = s.execute("laywalk", &json!({})).unwrap();
    let row = |n: &str| r["layers"].as_array().unwrap().iter().find(|l| l["name"] == n).unwrap().clone();
    assert_eq!((row("A-WALL")["objects"].as_u64(), row("A-WALL")["shown"].as_bool()), (Some(2), Some(true)));
    assert_eq!((row("A-DOOR")["objects"].as_u64(), row("A-DOOR")["shown"].as_bool()), (Some(1), Some(false)));
    assert_eq!(row("B-TEXT")["objects"].as_u64(), Some(0));
    for bad in
        [json!({ "layers": ["0", "NOPE"] }), json!({ "layers": [] }), json!({ "layers": "" }), json!({ "layers": 3 }), json!({ "layers": [1] })]
    {
        assert!(s.execute("laywalk", &bad).is_err(), "{bad}");
    }
    assert!(Arc::ptr_eq(&doc(&s), &before), "listing and refusals change nothing");
    s.execute("laywalk", &json!({ "layers": "a-*" })).unwrap();
    assert_eq!(visible(&doc(&s)), ["A-DOOR", "A-WALL"]);
    let kept = doc(&s);
    let r = s.execute("laywalk", &json!({ "layers": ["A-WALL", "A-DOOR"] })).unwrap();
    assert_eq!(r["changed"], false);
    assert!(Arc::ptr_eq(&doc(&s), &kept), "the same layers again are no step");
}

/// An edit made while the command runs (a program's, or a transparent command's) shows, and a
/// layer it renames or deletes is no longer one of those chosen.
#[test]
fn an_edit_during_the_walk_is_on_show() {
    let mut s = session();
    s.cmdline("LAYWALK").unwrap();
    s.cmdline("0,A-WALL").unwrap();
    s.execute("layer.new", &json!({ "name": "C-NEW" })).unwrap();
    assert!(s.shown_doc().unwrap().layer("C-NEW").is_some_and(|l| !l.on));
    s.execute("layer.set", &json!({ "name": "A-WALL", "newName": "A-WALL2" })).unwrap();
    assert_eq!(shown(&s), ["0"]);
    s.cmdline("K").unwrap();
    assert_eq!(visible(&doc(&s)), ["0"]);
}

/// A saved layer state can make a layer current that was off: undoing that with LAYERP goes back to
/// the layer that was current before, not to the one the state chose.
#[test]
fn layerp_after_a_restored_state_goes_back_to_the_layer_that_was_current() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "B", "current": true })).unwrap();
    s.execute("layerstate.save", &json!({ "name": "S" })).unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("layer.set", &json!({ "name": "B", "on": false })).unwrap();
    let look = |s: &Session| {
        let d = s.doc().unwrap();
        (d.header.str("CLAYER", ""), d.layer("B").unwrap().on)
    };
    s.execute("layerstate.restore", &json!({ "name": "S" })).unwrap();
    assert_eq!(look(&s), ("B".to_string(), true));
    s.execute("layerp", &json!({})).unwrap();
    assert_eq!(look(&s), ("0".to_string(), false));
}
