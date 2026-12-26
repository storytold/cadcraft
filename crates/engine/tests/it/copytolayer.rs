//! COPYTOLAYER: the JSON form and the typed form, with a destination picked, named or created, an
//! optional displacement, and Undo.

use cadcraft_doc::Handle;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn h(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn hex(hs: &[Handle]) -> Vec<String> {
    hs.iter().map(|h| h.hex()).collect()
}

/// A line on layer "0" (current) and one on layer "A", nothing selected.
fn scene() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "A", "color": 3 })).unwrap();
    let zero = h(&s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0]);
    let a = h(&s.execute("line", &json!({ "points": [[0, 5], [10, 5]] })).unwrap()["handles"][0]);
    s.doc_mut().unwrap().modify_entity(a, |e| e.common.layer = "A".into()).unwrap();
    s.set_selection(Vec::new());
    (s, zero, a)
}

fn layer_of(s: &Session, h: Handle) -> String {
    s.doc().unwrap().entity(h).unwrap().common.layer.clone()
}

fn model_len(s: &Session) -> usize {
    s.doc().unwrap().model.iter().count()
}

fn y_of(s: &Session, h: Handle) -> f64 {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        cadcraft_doc::EntityKind::Line(l) => l.a.y,
        k => panic!("{k:?}"),
    }
}

#[test]
fn json_form_copies_to_an_existing_layer_and_leaves_the_originals() {
    let (mut s, zero, a) = scene();
    let before = s.doc().unwrap().entity(zero).unwrap().clone();
    let undo = s.state().unwrap().undo.len();
    let r = s.execute("copytolayer", &json!({ "handles": hex(&[zero, a]), "layer": "a" })).unwrap();
    let copies: Vec<Handle> = r["handles"].as_array().unwrap().iter().map(h).collect();
    assert_eq!(copies.len(), 2);
    assert_eq!(model_len(&s), 4);
    assert_eq!(r["created"], false);
    for c in &copies {
        assert_eq!(layer_of(&s, *c), "A", "the layer is spelled as the drawing has it");
        assert!(![zero, a].contains(c), "new handles");
    }
    assert_eq!(layer_of(&s, zero), "0", "the original stays on its layer");
    assert_eq!(*s.doc().unwrap().entity(zero).unwrap(), before, "and is unchanged");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    s.undo().unwrap();
    assert_eq!(model_len(&s), 2);
}

#[test]
fn json_form_displaces_the_copies() {
    let (mut s, zero, _) = scene();
    let r = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": "A", "from": [0, 0], "to": [0, 7] })).unwrap();
    let c = h(&r["handles"][0]);
    assert_eq!(y_of(&s, c), y_of(&s, zero) + 7.0);
    assert_eq!(y_of(&s, zero), 0.0);
    let r = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": "A", "delta": [0, -2] })).unwrap();
    assert_eq!(y_of(&s, h(&r["handles"][0])), -2.0);
}

#[test]
fn json_form_creates_a_missing_layer_from_the_current_one() {
    let (mut s, zero, _) = scene();
    s.execute("layer.set", &json!({ "name": "0", "color": 5, "locked": true })).unwrap();
    let r = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": "New" })).unwrap();
    assert_eq!(r["created"], true);
    let d = s.doc().unwrap();
    let new = d.layer("New").expect("made");
    let cur = d.layer("0").unwrap();
    assert_eq!((new.color, new.locked, new.on, new.frozen), (cur.color, cur.locked, cur.on, cur.frozen));
    assert_eq!(layer_of(&s, h(&r["handles"][0])), "New");
    s.undo().unwrap();
    assert!(s.doc().unwrap().layer("New").is_none(), "one Undo takes the layer back too");
    assert_eq!(model_len(&s), 2);
}

#[test]
fn json_form_refuses_what_cannot_work_without_touching_the_drawing() {
    let (mut s, zero, _) = scene();
    s.doc_mut().unwrap().layers.push(cadcraft_doc::Layer::new("Site|Walls"));
    let undo = s.state().unwrap().undo.len();
    for p in [
        json!({ "handles": hex(&[zero]), "layer": "nosuch", "create": false }),
        json!({ "handles": hex(&[zero]), "layer": "Site|Walls" }),
        json!({ "handles": hex(&[zero]), "layer": "bad<name>" }),
        json!({ "handles": hex(&[zero]), "layer": "  " }),
        json!({ "handles": hex(&[zero]) }),
        json!({ "handles": hex(&[zero]), "layer": "A", "from": [0, 0] }),
        json!({ "handles": [], "layer": "A" }),
        json!({ "handles": hex(&[zero]), "layer": "A", "delta": "far" }),
        json!({ "handles": hex(&[zero]), "layer": "A", "delta": [1] }),
    ] {
        assert!(s.execute("copytolayer", &p).is_err(), "{p}");
    }
    assert_eq!(model_len(&s), 2);
    assert!(s.doc().unwrap().layer("nosuch").is_none() && s.doc().unwrap().layer("bad<name>").is_none());
    assert_eq!(s.state().unwrap().undo.len(), undo);
}

#[test]
fn copies_go_to_a_locked_layer_from_a_locked_layer() {
    let (mut s, zero, _) = scene();
    s.execute("layer.set", &json!({ "name": "0", "locked": true })).unwrap();
    s.execute("layer.set", &json!({ "name": "A", "locked": true })).unwrap();
    let r = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": "A" })).unwrap();
    assert_eq!(r["handles"].as_array().unwrap().len(), 1, "COPY makes copies of locked objects too");
    assert_eq!(layer_of(&s, h(&r["handles"][0])), "A");
}

#[test]
fn nothing_copyable_is_refused_before_a_layer_is_made() {
    let mut s = Session::new();
    let undo = s.state().unwrap().undo.len();
    // A handle that names no object cannot be copied.
    assert!(s.execute("copytolayer", &json!({ "handles": ["FFFF"], "layer": "Brand" })).is_err());
    assert!(s.doc().unwrap().layer("Brand").is_none());
    assert_eq!(s.state().unwrap().undo.len(), undo);
}

#[test]
fn typed_form_takes_the_layer_of_a_picked_object_then_exits_in_place() {
    let (mut s, zero, a) = scene();
    let undo = s.state().unwrap().undo.len();
    s.start("copytolayer").unwrap();
    assert!(s.picking_objects(), "{}", s.prompt_text());
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.prompt_text().contains("destination layer"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.prompt_text().contains("base point"), "{}", s.prompt_text());
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(model_len(&s), 3);
    let copy = s.doc().unwrap().model.iter().map(|e| e.handle).find(|x| ![zero, a].contains(x)).unwrap();
    assert_eq!(layer_of(&s, copy), "A");
    assert_eq!(layer_of(&s, zero), "0");
    assert!(s.selection().is_empty());
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    s.undo().unwrap();
    assert_eq!(model_len(&s), 2);
}

#[test]
fn typed_form_asks_before_creating_a_name_and_takes_a_displacement() {
    let (mut s, zero, _) = scene();
    s.set_selection(vec![zero]);
    s.start("copytolayer").unwrap();
    assert!(s.prompt_text().contains("destination layer"), "pickfirst objects are taken: {}", s.prompt_text());
    s.cmdline("n").unwrap();
    s.cmdline("Fresh").unwrap();
    assert!(s.prompt_text().contains("Create it?"), "{}", s.prompt_text());
    assert!(s.doc().unwrap().layer("Fresh").is_none(), "nothing is made before the answer");
    // No: back to the name.
    s.cmdline("n").unwrap();
    assert!(s.prompt_text().contains("destination layer name"), "{}", s.prompt_text());
    s.cmdline("Fresh").unwrap();
    s.input(Input::Enter).unwrap();
    // Base point, then a second point: the copy lands that far away.
    s.input(Input::Point(Vec2::new(1.0, 1.0))).unwrap();
    assert!(s.prompt_text().contains("second point"), "{}", s.prompt_text());
    s.input(Input::Point(Vec2::new(1.0, 4.0))).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let copy = s
        .doc()
        .unwrap()
        .model
        .iter()
        .map(|e| e.handle)
        .find(|x| ![zero].contains(x) && layer_of(&s, *x) == "Fresh")
        .expect("a copy on the new layer");
    assert_eq!(y_of(&s, copy), 3.0);
    assert_eq!(y_of(&s, zero), 0.0);
}

/// A name that differs from a layer's only in the case of an accented letter is no new layer: the
/// prompt says so at once instead of offering to make it.
#[test]
fn typed_form_does_not_offer_to_create_another_case_of_a_layer() {
    let (mut s, zero, _) = scene();
    s.execute("layer.new", &json!({ "name": "Étage" })).unwrap();
    s.set_selection(vec![zero]);
    s.start("copytolayer").unwrap();
    s.cmdline("Name").unwrap();
    s.cmdline("étage").unwrap();
    assert!(s.prompt_text().contains("destination layer"), "{}", s.prompt_text());
}

#[test]
fn typed_form_displacement_option_and_a_name_that_exists() {
    let (mut s, zero, _) = scene();
    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("n").unwrap();
    s.cmdline("a").unwrap();
    assert!(s.prompt_text().contains("base point"), "an existing name is taken without asking: {}", s.prompt_text());
    s.cmdline("d").unwrap();
    s.input(Input::Point(Vec2::new(0.0, 9.0))).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let copy = s.doc().unwrap().model.iter().map(|e| e.handle).find(|x| *x != zero && y_of(&s, *x) == 9.0).expect("displaced copy");
    assert_eq!(layer_of(&s, copy), "A");
}

#[test]
fn typed_form_with_no_destination_changes_nothing() {
    for esc in [false, true] {
        let (mut s, zero, _) = scene();
        let undo = s.state().unwrap().undo.len();
        s.start("copytolayer").unwrap();
        s.input(Input::Pick(vec![zero])).unwrap();
        s.input(Input::Enter).unwrap();
        if esc {
            s.cancel();
        } else {
            s.input(Input::Enter).unwrap();
        }
        assert!(s.running.is_none());
        assert_eq!(model_len(&s), 2);
        assert_eq!(s.state().unwrap().undo.len(), undo);
    }
}

#[test]
fn a_frozen_destination_says_the_copies_are_hidden() {
    let (mut s, zero, _) = scene();
    let shown = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": "A" })).unwrap();
    assert_eq!(shown["hidden"], false);
    s.execute("layer.set", &json!({ "name": "A", "frozen": true })).unwrap();
    let hidden = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": "A" })).unwrap();
    assert_eq!(hidden["hidden"], true);
}

#[test]
fn the_dash_name_starts_the_same_command() {
    let (mut s, zero, a) = scene();
    s.cmdline("-copytolayer").unwrap();
    assert!(s.picking_objects(), "{}", s.prompt_text());
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.prompt_text().contains("destination layer"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![a])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(model_len(&s), 3);
}

fn layer_names(s: &Session) -> Vec<String> {
    s.doc().unwrap().layers.iter().map(|l| l.name.clone()).collect()
}

/// A layer is named as the drawing stores it: ` A ` and `A` are two layers, and picking an object
/// on the first sends the copies there, in the typed and the JSON form alike.
#[test]
fn a_layer_name_with_surrounding_spaces_is_kept() {
    let (mut s, zero, a) = scene();
    s.doc_mut().unwrap().layers.push(cadcraft_doc::Layer::new(" A "));
    s.doc_mut().unwrap().modify_entity(a, |e| e.common.layer = " A ".into()).unwrap();
    let r = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": " A " })).unwrap();
    assert_eq!(layer_of(&s, h(&r["handles"][0])), " A ");
    assert_eq!(r["created"], false);
    let r = s.execute("copytolayer", &json!({ "handles": hex(&[zero]), "layer": "A" })).unwrap();
    assert_eq!(layer_of(&s, h(&r["handles"][0])), "A", "the plain name is the other layer");

    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![a])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let copy = s.doc().unwrap().model.iter().map(|e| e.handle).max_by_key(|h| h.0).unwrap();
    assert_eq!(layer_of(&s, copy), " A ");
    assert!(layer_names(&s).iter().filter(|n| n.trim() == "A").count() == 2, "no layer was made: {:?}", layer_names(&s));
}

/// The layer chosen at the prompt is gone (renamed) when the copy is made: nothing is made under the
/// old name and the drawing is left as it is, with a message.
#[test]
fn a_destination_renamed_while_the_prompt_waits_is_not_made_again() {
    let (mut s, zero, a) = scene();
    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.prompt_text().contains("base point"), "{}", s.prompt_text());
    s.execute("rename", &json!({ "table": "layer", "from": "A", "to": "A2" })).unwrap();
    s.log.clear();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.doc().unwrap().layer("A").is_none(), "{:?}", layer_names(&s));
    assert_eq!(model_len(&s), 2);
    assert!(s.log.iter().any(|l| l.contains("no layer")), "{:?}", s.log);
}

/// The destination picked at the prompt is gone when the copy is made, and a layer with the trimmed
/// name exists: the copy is refused, not sent to that other layer.
#[test]
fn a_picked_destination_that_is_gone_is_not_swapped_for_its_trimmed_name() {
    let (mut s, zero, a) = scene();
    s.doc_mut().unwrap().layers.push(cadcraft_doc::Layer::new(" A "));
    s.doc_mut().unwrap().modify_entity(a, |e| e.common.layer = " A ".into()).unwrap();
    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.prompt_text().contains("base point"), "{}", s.prompt_text());
    s.execute("rename", &json!({ "table": "layer", "from": " A ", "to": "B" })).unwrap();
    assert!(s.doc().unwrap().layer(" A ").is_none() && s.doc().unwrap().layer("A").is_some());
    let before = model_len(&s);
    s.log.clear();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(model_len(&s), before, "nothing was copied");
    assert!(s.log.iter().any(|l| l.contains("no layer")), "{:?}", s.log);
}

/// An object whose layer name is not in the table, and whose trimmed form is another layer: agreeing
/// to make it does not send the copy to that other layer.
#[test]
fn a_picked_name_missing_from_the_table_is_not_swapped_for_its_trimmed_form() {
    let (mut s, zero, a) = scene();
    s.doc_mut().unwrap().modify_entity(a, |e| e.common.layer = " A ".into()).unwrap();
    assert!(s.doc().unwrap().layer(" A ").is_none() && s.doc().unwrap().layer("A").is_some());
    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.prompt_text().contains("Create it?"), "{}", s.prompt_text());
    s.cmdline("y").unwrap();
    let before = model_len(&s);
    s.log.clear();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(model_len(&s), before, "nothing was copied");
    assert!(s.log.iter().any(|l| l.contains("no layer")), "{:?}", s.log);
}

/// Layers have no identity apart from their name: the command follows the chosen name, so a layer
/// that took the name while the prompt waited (the chosen one having been renamed) gets the copy.
#[test]
fn a_layer_that_took_the_chosen_name_while_the_prompt_waited_gets_the_copy() {
    let (mut s, zero, a) = scene();
    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.prompt_text().contains("base point"), "{}", s.prompt_text());
    s.execute("rename", &json!({ "table": "layer", "from": "A", "to": "A2" })).unwrap();
    s.doc_mut().unwrap().layers.push(cadcraft_doc::Layer::new("A"));
    let before = model_len(&s);
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(model_len(&s), before + 1, "{:?}", s.log);
    let copy = s.doc().unwrap().model.iter().map(|e| e.handle).max_by_key(|h| h.0).unwrap();
    assert_eq!(layer_of(&s, copy), "A", "the layer now named A");
}

/// Layers earlier in the table come and go while the prompt waits: the chosen layer did not change,
/// so the copy goes to it.
#[test]
fn deleting_an_earlier_layer_while_the_prompt_waits_does_not_change_the_destination() {
    let (mut s, zero, a) = scene();
    let at = s.doc().unwrap().layers.position_by_name("A").unwrap();
    s.doc_mut().unwrap().layers.insert(at, cadcraft_doc::Layer::new("X"));
    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Pick(vec![a])).unwrap();
    assert!(s.prompt_text().contains("base point"), "{}", s.prompt_text());
    s.execute("layer.delete", &json!({ "name": "X" })).unwrap();
    assert!(s.doc().unwrap().layer("X").is_none() && s.doc().unwrap().layer("A").is_some());
    let before = model_len(&s);
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(model_len(&s), before + 1, "{:?}", s.log);
    let copy = s.doc().unwrap().model.iter().map(|e| e.handle).max_by_key(|h| h.0).unwrap();
    assert_eq!(layer_of(&s, copy), "A");
}

/// The UCS at (10, 20), turned `deg` degrees. The line on layer 0 runs from world (0, 0) to (10, 0).
fn moved_ucs(deg: f64) -> (Session, Handle, Handle) {
    let (mut s, zero, a) = scene();
    s.execute("ucs", &json!({ "option": "origin", "origin": [10, 20] })).unwrap();
    if deg != 0.0 {
        s.execute("ucs", &json!({ "option": "z", "angle": deg })).unwrap();
    }
    (s, zero, a)
}

type Line = ((f64, f64), (f64, f64));

/// The lines on layer `layer`, other than `not`, as ((ax, ay), (bx, by)).
fn copies_on(s: &Session, layer: &str, not: &[Handle]) -> Vec<Line> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter(|e| e.common.layer == layer && !not.contains(&e.handle))
        .filter_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Line(l) => Some(((l.a.x, l.a.y), (l.b.x, l.b.y))),
            _ => None,
        })
        .collect()
}

/// Exactly one copy, and it is `want`.
fn is_copy(got: &[Line], want: Line) {
    assert_eq!(got.len(), 1, "{got:?}");
    let g = got[0];
    let pairs = [(g.0.0, want.0.0), (g.0.1, want.0.1), (g.1.0, want.1.0), (g.1.1, want.1.1)];
    assert!(pairs.iter().all(|(x, y)| (x - y).abs() < 1e-9), "{g:?} against {want:?}");
}

/// The typed `2,3` is a vector in the current UCS, whatever its origin: it is not added to (10, 20).
/// Turned 90 degrees, UCS X is world +Y and UCS Y is world -X, so the vector is world (-3, 2).
const TYPED_VECTOR: [(f64, Line); 2] = [(0.0, ((2.0, 3.0), (12.0, 3.0))), (90.0, ((-3.0, 2.0), (7.0, 2.0)))];

#[test]
fn a_typed_displacement_at_the_displacement_prompt_is_a_ucs_vector() {
    for (deg, want) in TYPED_VECTOR {
        let (mut s, zero, a) = moved_ucs(deg);
        s.start("copytolayer").unwrap();
        s.input(Input::Pick(vec![zero])).unwrap();
        s.input(Input::Enter).unwrap();
        s.cmdline("n").unwrap();
        s.cmdline("A").unwrap();
        s.cmdline("d").unwrap();
        assert!(s.prompt_text().contains("displacement"), "{}", s.prompt_text());
        s.cmdline("2,3").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        is_copy(&copies_on(&s, "A", &[zero, a]), want);
    }
}

#[test]
fn enter_at_the_second_point_takes_a_typed_first_point_as_the_ucs_vector() {
    for (deg, want) in TYPED_VECTOR {
        let (mut s, zero, a) = moved_ucs(deg);
        s.start("copytolayer").unwrap();
        s.input(Input::Pick(vec![zero])).unwrap();
        s.input(Input::Enter).unwrap();
        s.cmdline("n").unwrap();
        s.cmdline("A").unwrap();
        s.cmdline("2,3").unwrap();
        assert!(s.prompt_text().contains("second point"), "{}", s.prompt_text());
        s.input(Input::Enter).unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        is_copy(&copies_on(&s, "A", &[zero, a]), want);
    }
}

#[test]
fn a_picked_first_point_taken_with_enter_is_still_the_world_point() {
    // Only typed text is read as a vector: a clicked base point (12, 23) is the world point it is.
    let (mut s, zero, a) = moved_ucs(0.0);
    s.start("copytolayer").unwrap();
    s.input(Input::Pick(vec![zero])).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("n").unwrap();
    s.cmdline("A").unwrap();
    s.input(Input::Point(Vec2::new(12.0, 23.0))).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    is_copy(&copies_on(&s, "A", &[zero, a]), ((12.0, 23.0), (22.0, 23.0)));
}
