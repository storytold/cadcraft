//! Authoring dynamic blocks in the Block Editor (BPARAMETER, BACTION): parameters and actions
//! added to a block make its references dynamic, here and in files saved for AutoCAD.

use cadcraft_engine::doc::dynblock::{ActionKind, Mark, ParameterKind, dynamic_block, parameter_objects};
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn h(v: &Value) -> Handle {
    cadcraft_engine::cmd::curves::handle_value(v).unwrap()
}

/// Block "Box": a 10 × 5 rectangle from (5,5) and a circle on its right edge, base point (5,5),
/// and a reference at (100,0). Returns (rectangle, circle, reference): the block's objects.
fn boxed(s: &mut Session) -> (Value, Value, Value) {
    let made = |v: Value| if v["handle"].is_null() { v["handles"][0].clone() } else { v["handle"].clone() };
    let r = made(s.execute("rectang", &json!({ "p1": [5, 5], "p2": [15, 10] })).unwrap());
    let c = made(s.execute("circle", &json!({ "center": [15, 7.5], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "Box", "base": [5, 5], "handles": [r, c], "keep": "delete" })).unwrap();
    let i = s.execute("insert", &json!({ "name": "Box", "at": [100, 0] })).unwrap()["handle"].clone();
    let d = s.doc().unwrap();
    let b = d.block("Box").unwrap();
    let of = |rect: bool| json!(b.entities.iter().find(|e| matches!(e.kind, EntityKind::LwPolyline(_)) == rect).unwrap().handle.hex());
    (of(true), of(false), i)
}

/// The rectangle's corners in reference `i`'s block (block coordinates).
fn corners(s: &Session, i: &Value) -> Vec<(f64, f64)> {
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h(i)).unwrap().kind else { panic!() };
    let b = d.block(&ins.block).unwrap();
    b.entities
        .iter()
        .find_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some(p.vertices.iter().map(|v| (v.p.x, v.p.y)).collect()) } else { None })
        .unwrap()
}

#[test]
fn a_linear_stretch_authored_in_json_drives_references() {
    let mut s = Session::new();
    let (r, c, i) = boxed(&mut s);
    assert!(s.execute("bparameter", &json!({ "type": "linear", "start": [0, 0], "end": [10, 0] })).is_err(), "only in the Block Editor");
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    let p = s.execute("bparameter", &json!({ "type": "linear", "start": [0, 0], "end": [10, 0], "labelAt": [5, -2] })).unwrap();
    assert_eq!(p, json!({ "node": 1, "element": "Linear", "label": "Distance1" }));
    let a = s
        .execute("baction", &json!({ "parameter": "Distance1", "type": "stretch", "frame": [[8, -1], [12, 6]], "handles": [r, c], "at": [12, -2] }))
        .unwrap();
    assert_eq!(a, json!({ "node": 8, "name": "Stretch" }));

    // The editor draws them where they were given.
    let st = s.state().unwrap();
    let marks = st.block_edit.as_ref().unwrap().marks(&st.doc);
    assert!(
        matches!(&marks[0], Mark::Linear { base, end, offset, label, base_grip: true, end_grip: true, .. }
        if *base == Vec3::ZERO && *end == Vec3::new(10.0, 0.0, 0.0) && *offset == -2.0 && label == "Distance1"),
        "{marks:?}"
    );
    assert!(matches!(&marks[1], Mark::Action { at, name, .. } if *at == Vec3::new(12.0, -2.0, 0.0) && name == "Stretch"), "{marks:?}");

    s.execute("bclose", &json!({})).unwrap();
    // Stored in block coordinates: the base point (5,5) added back.
    let m = dynamic_block(s.doc().unwrap(), "Box").unwrap();
    let ParameterKind::Linear { base, end, .. } = &m.parameters[0].kind else { panic!() };
    assert_eq!((*base, *end), (Vec3::new(5.0, 5.0, 0.0), Vec3::new(15.0, 5.0, 0.0)));
    let ActionKind::Stretch { frame, vertices, .. } = &m.actions[0].kind else { panic!() };
    assert_eq!(frame, &[Vec2::new(13.0, 4.0), Vec2::new(17.0, 11.0)]);
    assert_eq!(vertices, &[(h(&r), vec![1, 2])], "the rectangle's right edge; the circle moves whole");
    assert_eq!(m.actions[0].selection, [h(&r), h(&c)]);

    s.execute("blocks.reference.set", &json!({ "handle": i, "name": "Distance1", "value": "15" })).unwrap();
    assert_eq!(corners(&s, &i), [(5.0, 5.0), (20.0, 5.0), (20.0, 10.0), (5.0, 10.0)]);
}

/// The handles of block `name`'s objects.
fn block_handles(s: &Session, name: &str) -> Vec<Handle> {
    s.doc().unwrap().block(name).unwrap().entities.iter().map(|e| e.handle).collect()
}

/// Saved under another name (BSAVEAS), a dynamic block keeps its parameters and actions in a graph
/// of its own, with objects of its own, and what was unsaved in the editor (a new object and an
/// action on it) is the copy's: the original is as the drawing had it. The editor goes on with the
/// copy, so a later BSAVE keeps its graph and handles; references to either change as before.
#[test]
fn bsaveas_gives_a_dynamic_block_its_own_graph() {
    let mut s = Session::new();
    let (r, c, i) = boxed(&mut s);
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    s.execute("bparameter", &json!({ "type": "linear", "start": [0, 0], "end": [10, 0], "labelAt": [5, -2] })).unwrap();
    s.execute("baction", &json!({ "parameter": "Distance1", "type": "stretch", "frame": [[8, -1], [12, 6]], "handles": [r, c], "at": [12, -2] }))
        .unwrap();
    s.execute("bsave", &json!({})).unwrap();
    // Unsaved: a new circle, moved by the distance.
    let made = |v: Value| if v["handle"].is_null() { v["handles"][0].clone() } else { v["handle"].clone() };
    let n = made(s.execute("circle", &json!({ "center": [2, 2], "radius": 0.5 })).unwrap());
    s.execute("baction", &json!({ "parameter": "Distance1", "type": "move", "handles": [n], "at": [2, -4] })).unwrap();
    s.set_selection(vec![h(&n)]);
    s.execute("bsaveas", &json!({ "name": "Box2" })).unwrap();
    let selected = s.selection();
    assert_eq!(selected.len(), 1);
    assert_ne!(selected[0], h(&n));
    assert!(s.doc().unwrap().model.contains(selected[0]));
    assert!(s.doc().unwrap().block("Box2").unwrap().entities.contains(selected[0]));
    let check = |s: &Session| {
        let d = s.doc().unwrap();
        let (a, b) = (dynamic_block(d, "Box").unwrap(), dynamic_block(d, "Box2").expect("the copy has dynamic data"));
        assert_eq!((a.parameters.len(), a.actions.len()), (1, 1), "the original keeps what the drawing had");
        assert_eq!((b.parameters.len(), b.actions.len()), (1, 2), "the copy has what the editor had");
        assert_ne!(a.parameters[0].handle, b.parameters[0].handle, "its own graph objects");
        let (own, copy) = (block_handles(s, "Box"), block_handles(s, "Box2"));
        assert!(own.iter().all(|h| !copy.contains(h)), "no handle in two blocks");
        assert_eq!(a.actions[0].selection, [h(&r), h(&c)], "the original's action is unchanged");
        for act in &a.actions {
            assert!(act.selection.iter().all(|x| own.contains(x)), "the original's graph names only its own objects");
        }
        for act in &b.actions {
            assert!(act.selection.iter().all(|x| copy.contains(x)), "{:?} in {:?}", act.selection, copy);
        }
    };
    check(&s);
    // The editor edits the copy now: saving again keeps its graph and handles. Its history from
    // before the copy is gone, so an undo can't bring back handles the copy doesn't have.
    let _ = s.execute("undo", &json!({}));
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    check(&s);

    // A reference to the copy stretches; the original's reference does too.
    let j = s.execute("insert", &json!({ "name": "Box2", "at": [200, 0] })).unwrap()["handle"].clone();
    s.execute("blocks.reference.set", &json!({ "handle": j, "name": "Distance1", "value": "15" })).unwrap();
    assert_eq!(corners(&s, &j), [(5.0, 5.0), (20.0, 5.0), (20.0, 10.0), (5.0, 10.0)]);
    s.execute("blocks.reference.set", &json!({ "handle": i, "name": "Distance1", "value": "12" })).unwrap();
    assert_eq!(corners(&s, &i), [(5.0, 5.0), (17.0, 5.0), (17.0, 10.0), (5.0, 10.0)]);
}

/// A dynamic block replaced by BSAVEAS with a block that isn't dynamic keeps none of its old graph.
#[test]
fn bsaveas_over_a_dynamic_block_leaves_none_of_its_old_graph() {
    let mut s = Session::new();
    let (r, c, _) = boxed(&mut s);
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    s.execute("bparameter", &json!({ "type": "linear", "start": [0, 0], "end": [10, 0], "labelAt": [5, -2] })).unwrap();
    s.execute("baction", &json!({ "parameter": "Distance1", "type": "stretch", "frame": [[8, -1], [12, 6]], "handles": [r, c], "at": [12, -2] }))
        .unwrap();
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    let graph_objects = s.doc().unwrap().foreign.objects.len();
    // A copy, with a graph of its own.
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    s.execute("bsaveas", &json!({ "name": "Box2" })).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    assert!(dynamic_block(s.doc().unwrap(), "Box2").is_some());
    assert!(s.doc().unwrap().foreign.objects.len() > graph_objects, "the copy's graph objects");
    // Plain block "Plain" replaces it.
    let made = |v: Value| if v["handle"].is_null() { v["handles"][0].clone() } else { v["handle"].clone() };
    let ci = made(s.execute("circle", &json!({ "center": [50, 50], "radius": 2 })).unwrap());
    s.execute("block", &json!({ "name": "Plain", "base": [50, 50], "handles": [ci], "keep": "delete" })).unwrap();
    s.execute("bedit", &json!({ "name": "Plain" })).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [1, 1]]})).unwrap();
    s.execute("bsaveas", &json!({ "name": "Box2", "replace": true })).unwrap();
    assert!(dynamic_block(s.doc().unwrap(), "Box2").is_none(), "the live editor has no stale graph");
    s.execute("u", &json!({})).unwrap();
    assert!(dynamic_block(s.doc().unwrap(), "Box2").is_none(), "undo cannot resurrect the replaced graph");
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(dynamic_block(d, "Box2").is_none(), "Box2 is the plain block now");
    assert_eq!(d.foreign.objects.len(), graph_objects, "only Box's graph is left");
    assert!(dynamic_block(d, "Box").is_some(), "Box is untouched");
}

#[test]
fn evaluated_reference_keeps_its_named_definition_during_purge() {
    let mut s = Session::new();
    let (r, _, i) = boxed(&mut s);
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    s.execute("bparameter", &json!({"type":"linear","start":[0,0],"end":[10,0]})).unwrap();
    s.execute("baction", &json!({"parameter":"Distance1","type":"move","handles":[r]})).unwrap();
    s.execute("bclose", &json!({"save":true})).unwrap();
    s.execute("blocks.reference.set", &json!({"handle":i,"name":"Distance1","value":"20"})).unwrap();
    let EntityKind::Insert(ins) = &s.doc().unwrap().entity(h(&i)).unwrap().kind else { panic!("expected insert") };
    assert_ne!(ins.block, "Box");
    s.execute("purge", &json!({"type":"blocks","names":"*"})).unwrap();
    assert!(dynamic_block(s.doc().unwrap(), "Box").is_some());
    s.execute("blocks.reference.set", &json!({"handle":i,"name":"Distance1","value":"25"})).unwrap();
}

#[test]
fn bparameter_and_baction_ask_as_autocad_does() {
    let mut s = Session::new();
    let (r, _, i) = boxed(&mut s);
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    s.script("BPARAMETER L 0,0 10,0 5,-2\n").unwrap();
    assert_eq!(s.current_prompt().map(|p| p.message), Some("Enter number of grips".to_string()));
    s.script("\n").unwrap();
    assert!(s.running.is_none(), "Enter takes the default two grips");
    s.script("BACTION 10,0\nT\n\n8,-1 12,6\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Select objects");
    s.input(Input::Pick(vec![h(&r)])).unwrap();
    s.script("\n12,-2\n").unwrap();
    assert!(s.running.is_none());
    // A point parameter and a move of the circle, its prompts' own order.
    s.script("BPARAMETER O\n10,2.5 11,3.5 1\n").unwrap();
    s.script("BACTION 10,2.5\nM\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Select objects", "a point parameter asks no parameter point");
    let circle = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Circle(_))).unwrap().handle;
    s.input(Input::Pick(vec![circle])).unwrap();
    s.script("\n12,1\n").unwrap();
    s.script("BCLOSE\n\n").unwrap();

    let m = dynamic_block(s.doc().unwrap(), "Box").unwrap();
    let names: Vec<_> = m.parameters.iter().map(|p| p.kind.label().unwrap_or("-")).chain(m.actions.iter().map(|a| a.name.as_str())).collect();
    assert_eq!(names, ["Distance1", "Position1", "Stretch", "Move"]);
    s.execute("blocks.reference.set", &json!({ "handle": i, "name": "Distance1", "value": "12" })).unwrap();
    assert_eq!(corners(&s, &i), [(5.0, 5.0), (17.0, 5.0), (17.0, 10.0), (5.0, 10.0)]);
}

#[test]
fn types_not_available_yet_say_so() {
    let mut s = Session::new();
    boxed(&mut s);
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    for t in ["polar", "xy", "flip", "base", "alignment"] {
        let e = s.execute("bparameter", &json!({ "type": t, "start": [0, 0], "end": [1, 0] })).unwrap_err().to_string();
        assert!(e.contains("not available yet"), "{t}: {e}");
    }
    s.execute("bparameter", &json!({ "type": "linear", "start": [0, 0], "end": [10, 0] })).unwrap();
    let e = s.execute("baction", &json!({ "parameter": 1, "type": "scale", "handles": [] })).unwrap_err().to_string();
    assert!(e.contains("handles"), "{e}");
    let any = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    let e = s.execute("baction", &json!({ "parameter": 1, "type": "flip", "handles": [any] })).unwrap_err().to_string();
    assert!(e.contains("not available yet"), "{e}");
}

#[test]
fn hostile_authoring_params_never_panic() {
    let mut s = Session::new();
    let (r, _, _) = boxed(&mut s);
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    for p in [
        json!(null),
        json!([]),
        json!({ "type": 5 }),
        json!({ "type": "linear" }),
        json!({ "type": "linear", "start": [0, 0], "end": [0, 0] }),
        json!({ "type": "linear", "start": [1e308, 0], "end": [-1e308, 0], "labelAt": [1e308, 1e308] }),
        json!({ "type": "linear", "start": [1e308, 0], "end": [-1e308, 0] }),
        json!({ "type": "linear", "start": [0, 0], "end": [1, 0], "grips": 3 }),
        json!({ "type": "linear", "start": [0, 0], "end": [1, 0], "grips": -1 }),
        json!({ "type": "point", "at": "nan,nan" }),
        json!({ "type": "point", "at": [0, 0], "grips": 2 }),
        json!({ "type": "point", "at": [0, 0], "label": 7 }),
    ] {
        let _ = s.execute("bparameter", &p);
    }
    let far = s.execute("bparameter", &json!({ "type": "linear", "start": [1e308, 0], "end": [-1e308, 0] }));
    assert!(far.is_err(), "an infinite distance between finite points is refused: {far:?}");
    s.execute("bparameter", &json!({ "type": "linear", "start": [0, 0], "end": [10, 0] })).unwrap();
    let many: Vec<Value> = (0..20_001).map(|_| r.clone()).collect();
    let poly: Vec<[f64; 2]> = (0..20_001).map(|i| [i as f64, (i % 2) as f64]).collect();
    for p in [
        json!(null),
        json!({ "parameter": 99, "type": "move", "handles": [r] }),
        json!({ "parameter": "Nope", "type": "move", "handles": [r] }),
        json!({ "parameter": [], "type": "move", "handles": [r] }),
        json!({ "parameter": 1, "type": "move", "handles": ["zz"] }),
        json!({ "parameter": 1, "type": "move", "handles": ["FFFFFF"] }),
        json!({ "parameter": 1, "type": "move", "handles": many }),
        json!({ "parameter": 1, "type": "stretch", "handles": [r] }),
        json!({ "parameter": 1, "type": "stretch", "handles": [r], "frame": [[0, 0]] }),
        json!({ "parameter": 1, "type": "stretch", "handles": [r], "polygon": poly }),
        json!({ "parameter": 1, "type": "stretch", "handles": [r], "frame": [[100, 100], [101, 101]] }),
        json!({ "parameter": 1, "type": "move", "point": "middle", "handles": [r] }),
    ] {
        assert!(s.execute("baction", &p).is_err(), "{p}");
    }
    // Cancelling either command midway changes nothing.
    let before = s.doc().unwrap().foreign.clone();
    s.script("BPARAMETER L 0,0\n").unwrap();
    s.input(Input::Cancel).unwrap();
    s.script("BACTION 5,0\nT\n").unwrap();
    s.input(Input::Cancel).unwrap();
    assert_eq!(s.doc().unwrap().foreign, before);
}

/// The edited block's visibility states: (name, visible objects, active parameter objects).
fn states(s: &Session) -> Vec<(String, Vec<Handle>, Vec<Handle>)> {
    let st = s.state().unwrap();
    let name = st.block_edit.as_ref().map_or("Box".to_string(), |b| b.name.clone());
    let m = dynamic_block(s.doc().unwrap(), &name).unwrap();
    m.parameters
        .into_iter()
        .find_map(|p| match p.kind {
            ParameterKind::Visibility { states, .. } => Some(states.into_iter().map(|s| (s.name, s.visible, s.active)).collect()),
            _ => None,
        })
        .unwrap()
}

fn hidden(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().hidden_objects.iter().copied().collect()
}

/// A parameter's object and its grips' (what a visibility state lists as active).
fn param_objects(s: &Session, node: i32) -> Vec<Handle> {
    parameter_objects(&dynamic_block(s.doc().unwrap(), "Box").unwrap(), Some(node))
}

/// The states AutoCAD made in the same steps (recorded with -BVSTATE, BVHIDE and BVSHOW):
/// Hide all hides objects and parameters; Show all shows them all; Current visibility copies;
/// an object drawn or a parameter added shows in the state the editor shows only.
#[test]
fn visibility_states_follow_autocads_rules() {
    let mut s = Session::new();
    let (r, c, i) = boxed(&mut s);
    let (r, c) = (h(&r), h(&c));
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    assert!(s.execute("bvstate", &json!({})).is_err(), "no visibility parameter yet");
    s.execute("bparameter", &json!({ "type": "linear", "start": [0, -1], "end": [10, -1] })).unwrap();
    let v = s.execute("bparameter", &json!({ "type": "visibility", "at": [0, 6] })).unwrap();
    assert_eq!(v["label"], "Visibility1");
    let linear = param_objects(&s, 1);
    assert_eq!(linear.len(), 3, "the parameter and its two grips");
    assert_eq!(states(&s), [("VisibilityState0".to_string(), vec![r, c], linear.clone())]);

    let out = s.execute("bvstate", &json!({ "new": "Hid", "visibility": "hide" })).unwrap();
    assert_eq!(out, json!({ "current": "Hid", "states": ["VisibilityState0", "Hid"] }));
    assert_eq!(hidden(&s), [r, c], "the editor shows the new state");
    s.execute("bvshow", &json!({ "handles": [c.hex()] })).unwrap();
    assert_eq!(hidden(&s), [r]);
    s.execute("bvstate", &json!({ "new": "Shown", "visibility": "show" })).unwrap();
    s.execute("bvhide", &json!({ "handles": [r.hex()] })).unwrap();
    s.execute("bvstate", &json!({ "new": "Copy" })).unwrap();
    s.execute("bvhide", &json!({ "handles": [c.hex()], "all": true })).unwrap();
    s.execute("bvstate", &json!({ "set": "hid" })).unwrap();
    let p = s.execute("bparameter", &json!({ "type": "point", "at": [2, 2] })).unwrap()["node"].as_i64().unwrap() as i32;
    let point = param_objects(&s, p);
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 5]] })).unwrap();
    let line = h(&if line["handle"].is_null() { line["handles"][0].clone() } else { line["handle"].clone() });
    s.execute("bsave", &json!({})).unwrap();
    let want = [
        ("VisibilityState0".to_string(), vec![r], linear.clone()),
        ("Hid".to_string(), vec![line], point),
        ("Shown".to_string(), vec![], linear.clone()),
        ("Copy".to_string(), vec![], linear.clone()),
    ];
    assert_eq!(states(&s), want);

    // Rename and delete; the last state stays.
    s.execute("bvstate", &json!({ "rename": "Copy", "to": "Spare" })).unwrap();
    let out = s.execute("bvstate", &json!({ "delete": ["Spare", "Shown"] })).unwrap();
    assert_eq!(out, json!({ "current": "Hid", "states": ["VisibilityState0", "Hid"] }));
    assert!(s.execute("bvstate", &json!({ "delete": ["VisibilityState0", "Hid"] })).is_err());
    assert!(s.execute("bvstate", &json!({ "new": "hid" })).is_err(), "names are case-insensitive");
    s.execute("bclose", &json!({})).unwrap();
    assert!(s.doc().unwrap().hidden_objects.is_empty(), "the editor's hiding stays in the editor");

    // A reference shows each state's objects.
    s.execute("blocks.reference.set", &json!({ "handle": i, "name": "Visibility1", "value": "Hid" })).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h(&i)).unwrap().kind else { panic!() };
    let shown: Vec<bool> = d.block(&ins.block).unwrap().entities.iter().map(|e| e.common.visible).collect();
    assert_eq!(shown, [false, false, true], "only the line drawn in Hid");
}

#[test]
fn visibility_mask_stays_consistent_after_undo_redo() {
    let mut s = Session::new();
    let (r, c, _) = boxed(&mut s);
    let (r, c) = (h(&r), h(&c));
    s.execute("bedit", &json!({"name": "Box"})).unwrap();
    s.execute("bparameter", &json!({"type": "visibility", "at": [0, 6]})).unwrap();
    s.execute("bvstate", &json!({"new": "Hid", "visibility": "hide"})).unwrap();
    assert_eq!(hidden(&s), [r, c]);

    s.execute("bvshow", &json!({"handles": [c.hex()]})).unwrap();
    assert_eq!(hidden(&s), [r]);

    s.execute("bvstate", &json!({"set": "VisibilityState0"})).unwrap();
    assert!(hidden(&s).is_empty());

    let undone = s.execute("undo", &json!({})).unwrap();
    assert_eq!(undone["undone"].as_array().unwrap().len(), 1);
    assert_eq!(hidden(&s), [r], "undo restores the partially hidden state");
    assert_eq!(s.execute("bvstate", &json!({})).unwrap()["current"], "Hid");

    let redone = s.execute("redo", &json!({})).unwrap();
    assert_eq!(redone["redone"].as_array().unwrap().len(), 1);
    assert!(hidden(&s).is_empty(), "Inconsistent visibility after redo");
    assert_eq!(s.execute("bvstate", &json!({})).unwrap()["current"], "VisibilityState0");
}

#[test]
fn undoing_creation_restores_the_previous_visibility_state() {
    let mut s = Session::new();
    let (r, c, _) = boxed(&mut s);
    s.execute("bedit", &json!({"name": "Box"})).unwrap();
    s.execute("bparameter", &json!({"type": "visibility", "at": [0, 6]})).unwrap();
    s.execute("bvstate", &json!({"new": "B", "visibility": "hide"})).unwrap();
    s.execute("bvstate", &json!({"new": "C", "visibility": "show"})).unwrap();
    s.undo().unwrap();
    assert_eq!(hidden(&s), [h(&r), h(&c)]);
    assert_eq!(s.execute("bvstate", &json!({})).unwrap()["current"], "B");
    s.redo().unwrap();
    assert!(hidden(&s).is_empty());
    assert_eq!(s.execute("bvstate", &json!({})).unwrap()["current"], "C");
}

#[test]
fn visibility_commands_ask_as_autocad_does() {
    let mut s = Session::new();
    let (r, c, _) = boxed(&mut s);
    let (r, c) = (h(&r), h(&c));
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    s.script("BPARAMETER V\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify parameter location");
    s.script("0,6\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Enter number of grips");
    s.script("\n").unwrap();
    assert!(s.running.is_none());
    s.script("-BVSTATE\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Enter an option");
    s.script("N\nHid\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Enter object visibility for new state");
    s.script("H\n").unwrap();
    assert!(s.running.is_none());
    assert_eq!(hidden(&s), [r, c]);
    s.script("BVSTATE\nS\n?\n").unwrap();
    s.script("VisibilityState0\n").unwrap();
    assert!(s.running.is_none());
    assert!(hidden(&s).is_empty());
    s.script("BVHIDE\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Select objects");
    s.input(Input::Pick(vec![c])).unwrap();
    s.script("\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Hide for current state or all visibility states");
    s.script("A\n").unwrap();
    assert_eq!(hidden(&s), [c]);
    // BVMODE 1 leaves hidden objects on the canvas (dimmed there) so BVSHOW can pick them.
    s.execute("setvar", &json!({ "name": "BVMODE", "value": 1 })).unwrap();
    assert!(hidden(&s).is_empty());
    s.script("BVSHOW\n").unwrap();
    s.input(Input::Pick(vec![c])).unwrap();
    s.script("\n\n").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.execute("getvar", &json!({ "name": "BVMODE" })).unwrap()["value"], json!(1));
    s.execute("setvar", &json!({ "name": "BVMODE", "value": 0 })).unwrap();
    assert!(hidden(&s).is_empty(), "the circle shows in the current state again");
    s.script("BVHIDE\n").unwrap();
    s.input(Input::Pick(vec![c])).unwrap();
    s.script("\nA\n").unwrap();
    assert_eq!(hidden(&s), [c]);
    s.script("BVSTATE\nD\nHid\n").unwrap();
    assert_eq!(states(&s), [("VisibilityState0".to_string(), vec![r], vec![])]);
}

#[test]
fn hostile_visibility_params_never_panic() {
    let mut s = Session::new();
    let (r, _, _) = boxed(&mut s);
    assert!(s.execute("bvhide", &json!({ "handles": [r] })).is_err(), "only in the Block Editor");
    s.execute("bedit", &json!({ "name": "Box" })).unwrap();
    s.execute("bparameter", &json!({ "type": "visibility", "at": [0, 6] })).unwrap();
    assert!(s.execute("bparameter", &json!({ "type": "visibility", "at": [0, 6] })).is_err(), "one per block");
    let many: Vec<Value> = (0..20_001).map(|_| r.clone()).collect();
    for (cmd, p) in [
        ("bvstate", json!(null)),
        ("bvstate", json!({ "new": "" })),
        ("bvstate", json!({ "new": 5 })),
        ("bvstate", json!({ "new": "X", "visibility": "sideways" })),
        ("bvstate", json!({ "set": "Nope" })),
        ("bvstate", json!({ "delete": 7 })),
        ("bvstate", json!({ "delete": [] })),
        ("bvstate", json!({ "delete": "Nope" })),
        ("bvstate", json!({ "rename": "VisibilityState0" })),
        ("bvstate", json!({ "rename": "Nope", "to": "X" })),
        ("bvstate", json!({ "ops": 5 })),
        ("bvstate", json!({ "ops": [{ "ops": [] }] })),
        ("bvstate", json!({ "ops": [7] })),
        ("bvstate", json!({ "ops": (0..1_001).map(|_| json!({})).collect::<Vec<_>>() })),
        ("bvstate", json!({ "order": ["Nope"] })),
        ("bvstate", json!({ "order": ["VisibilityState0", "VisibilityState0"] })),
        ("bvstate", json!({ "order": [] })),
        ("bvstate", json!({ "order": 3 })),
        ("bvhide", json!({ "handles": [] })),
        ("bvhide", json!({ "handles": ["zz"] })),
        ("bvhide", json!({ "handles": ["FFFFFF"] })),
        ("bvhide", json!({ "handles": many })),
        ("bvshow", json!({ "handles": [r], "all": "yes" })),
        ("bparameter", json!({ "type": "visibility", "at": [f64::MAX, 0], "grips": 9 })),
    ] {
        let _ = s.execute(cmd, &p);
    }
    for i in 0..50 {
        s.execute("bvstate", &json!({ "new": format!("S{i}"), "visibility": "show" })).unwrap();
    }
    // Reordering keeps every state and the one shown.
    s.execute("bvstate", &json!({ "set": "S3" })).unwrap();
    let mut names: Vec<String> = (0..50).rev().map(|i| format!("S{i}")).collect();
    names.push("VisibilityState0".into());
    let out = s.execute("bvstate", &json!({ "order": names })).unwrap();
    assert_eq!((&out["current"], &out["states"][0], &out["states"][50]), (&json!("S3"), &json!("S49"), &json!("VisibilityState0")));
    s.script("-BVSTATE\nD\n,,,\n").unwrap();
    s.input(Input::Cancel).unwrap();
    assert!(s.running.is_none());
}

#[test]
fn dynamic_actions_survive_library_and_clipboard_transfers() {
    use cadcraft_engine::cmd::clipboard;
    use cadcraft_engine::doc::Drawing;
    crate::refedit_xref::hooks();
    let mut s = Session::new();
    let (r, c, i) = boxed(&mut s);
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    s.script("BPARAMETER L 0,0 10,0 5,-2\n\n").unwrap();
    let arc = s.execute("arc", &json!({"center":[0,0],"radius":5,"start":0,"end":30})).unwrap()["handle"].clone();
    s.script("BACTION 5,0\nScale\n0,0\n").unwrap();
    s.input(Input::Pick(vec![h(&r), h(&arc)])).unwrap();
    s.script("\n0,-2\n").unwrap();
    s.script("BACTION 5,0\nArray\n4\n").unwrap();
    s.input(Input::Pick(vec![h(&c)])).unwrap();
    s.script("\n0,-3\n").unwrap();
    s.script("BPARAMETER R 0,3 10,3\n\n").unwrap();
    s.script("BACTION 0,3\n").unwrap();
    s.input(Input::Pick(vec![h(&r)])).unwrap();
    s.script("\n0,-4\nBCLOSE\n\n").unwrap();
    let set = |s: &mut Session, i: &Value, name: &str, v: &str| {
        s.execute("blocks.reference.set", &json!({"handle":i,"name":name,"value":v})).unwrap();
    };
    let path = std::env::temp_dir().join(format!("cadcraft-dynamic-transfer-{}.dxf", std::process::id()));
    std::fs::write(&path, cadcraft_io::write_dxf(s.doc().unwrap())).unwrap();
    set(&mut s, &i, "Distance1", "20");
    assert_eq!(corners(&s, &i)[2], (25., 15.));
    s.execute("rename", &json!({"table":"block","from":"Box","to":"Wood Window"})).unwrap();
    assert_eq!(cadcraft_engine::doc::dynblock::reference(s.doc().unwrap(), h(&i)).unwrap().definition, "Wood Window");
    s.execute("copyclip", &json!({"handles":[i]})).unwrap();
    let text = clipboard::system_text(&s).unwrap();
    for mode in ["clipboard", "system", "library"] {
        s.open_drawing(Drawing::new_metric(), mode, None);
        let dest = if mode == "library" {
            s.execute("blocklibimport", &json!({"path":path,"block":"Box","name":"Window"})).unwrap();
            s.execute("insert", &json!({"name":"Window","at":[20,5]})).unwrap()["handle"].clone()
        } else {
            if mode == "system" {
                assert!(clipboard::load_system_text(&mut s, &text));
            }
            s.execute("pasteclip", &json!({"at":[20,5]})).unwrap()["handles"][0].clone()
        };
        if mode != "library" {
            assert_eq!(corners(&s, &dest)[2], (25., 15.), "{mode}");
        }
        let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
        s.open_drawing(reopened, "reopened", None);
        set(&mut s, &dest, "Distance1", "12");
        assert_eq!(corners(&s, &dest)[2], (17., 11.), "{mode}");
        let d = s.doc().unwrap();
        let EntityKind::Insert(ins) = &d.entity(h(&dest)).unwrap().kind else { panic!() };
        assert_eq!(d.block(&ins.block).unwrap().entities.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count(), 3, "{mode}");
        let swing = d.block(&ins.block).unwrap().entities.iter().find_map(|e| if let EntityKind::Arc(a) = &e.kind { Some(a) } else { None }).unwrap();
        assert!((swing.radius - 6.).abs() < 1e-8 && (swing.end - swing.start - 30_f64.to_radians()).abs() < 1e-8, "{mode}");
        set(&mut s, &dest, "Angle1", "90");
        let rotated = corners(&s, &dest);
        assert!((rotated[1].0 - rotated[0].0).abs() < 1e-8 && rotated[1].1 > rotated[0].1, "{mode}: {rotated:?}");
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn rotation_preserves_existing_stretch_and_its_grip() {
    let mut s = Session::new();
    let (r, c, i) = boxed(&mut s);
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    s.execute("bparameter", &json!({"type":"linear","start":[0,0],"end":[10,0],"labelAt":[5,-2]})).unwrap();
    s.execute("baction", &json!({"parameter":"Distance1","type":"stretch","frame":[[8,-1],[12,6]],"handles":[r,c],"at":[12,-2]})).unwrap();
    s.execute("bclose", &json!({"save":true})).unwrap();
    s.execute("blocks.reference.set", &json!({"handle":i,"name":"Distance1","value":"15"})).unwrap();
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    for input in ["BPARAMETER", "Rotation", "0,0", "0,4", ""] {
        s.cmdline(input).unwrap();
    }
    let st = s.state().unwrap();
    let marks = st.block_edit.as_ref().unwrap().marks(&st.doc);
    assert!(marks.iter().any(|m| matches!(m, Mark::Linear { .. })));
    let model = dynamic_block(&st.doc, "Box").unwrap();
    assert_eq!(model.parameters.len(), 2);
    assert_eq!(model.actions.len(), 1);
    assert!(marks.iter().any(|m| matches!(m, Mark::Rotation{base,end,grip:true,..} if base.xy()==Vec2::ZERO && end.xy()==Vec2::new(0.,4.))));
    s.script("BACTION 0,4\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Select objects");
    s.input(Input::Pick(vec![h(&r), h(&c)])).unwrap();
    s.script("\n0,5\n").unwrap();
    s.execute("bclose", &json!({"save":true})).unwrap();
    let d = s.doc().unwrap();
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    for drawing in [d, &reopened] {
        let m = dynamic_block(drawing, "Box").unwrap();
        assert_eq!(m.parameters.len(), 2);
        assert_eq!(m.actions.len(), 2);
        let grips = cadcraft_engine::doc::dynblock::grips(drawing, h(&i));
        for name in ["Distance1", "Angle1"] {
            assert!(grips.iter().any(|g| g.property == name), "{name} missing: {grips:?}");
        }
    }
    s.execute("blocks.reference.set", &json!({"handle":i,"name":"Distance1","value":"18"})).unwrap();
    assert_eq!(corners(&s, &i)[1], (23., 5.));
    s.execute("blocks.reference.set", &json!({"handle":i,"name":"Angle1","value":"90"})).unwrap();
    let (x, y) = corners(&s, &i)[1];
    assert!(Vec2::new(x, y).near(Vec2::new(5., 23.), 1e-8), "{x},{y}");
}

#[test]
fn rotation_tip_can_be_picked_on_a_linear_parameter() {
    let mut s = Session::new();
    boxed(&mut s);
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    s.script("BPARAMETER L 0,0 10,0 5,-2 1\nBPARAMETER R 0,0 4,0 1\nBACTION 4,0\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Select objects");
}

#[test]
fn choosing_one_rotation_grip_preserves_both_linear_actions() {
    let mut s = Session::new();
    let (r, c, _) = boxed(&mut s);
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    s.script("BPARAMETER L 0,0 10,0 5,-2 1\n").unwrap();
    s.execute("baction", &json!({"parameter":"Distance1","type":"stretch","frame":[[8,-1],[12,6]],"handles":[r],"at":[12,-2]})).unwrap();
    s.execute("baction", &json!({"parameter":"Distance1","type":"scale","handles":[c],"pivot":[0,0],"at":[12,-4]})).unwrap();
    s.execute("bclose", &json!({"save":true})).unwrap();
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    s.open_drawing(reopened, "window", None);
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    let marks = |s: &Session| {
        let st = s.state().unwrap();
        st.block_edit.as_ref().unwrap().marks(&st.doc)
    };
    let before = marks(&s);
    assert_eq!(before.len(), 3);
    s.script("BPARAMETER Rotation 0,0 4,0\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Enter number of grips");
    s.cmdline("1").unwrap();
    assert!(s.running.is_none());
    let after = marks(&s);
    for mark in before {
        assert!(after.contains(&mark), "lost {mark:?} after choosing one grip: {after:?}");
    }
    assert_eq!(after.len(), 4);
}

#[test]
fn bvstate_updates_lookup_rows_and_rolls_back_failed_operations() {
    use cadcraft_engine::doc::dynblock::{TableColumn, set_lookup_table};

    let mut s = Session::new();
    boxed(&mut s);
    s.execute("bedit", &json!({"name": "Box"})).unwrap();

    let vis = s
        .execute(
            "bparameter",
            &json!({
                "type": "visibility", "at": [0, 6]
            }),
        )
        .unwrap()["node"]
        .as_i64()
        .unwrap() as i32;

    s.execute("bvstate", &json!({"new": "Small"})).unwrap();

    let lk = s
        .execute(
            "bparameter",
            &json!({
                "type": "lookup", "at": [0, 8]
            }),
        )
        .unwrap()["node"]
        .as_i64()
        .unwrap() as i32;

    let act = s
        .execute(
            "baction",
            &json!({
                "type": "lookup", "parameter": lk, "at": [0, 9]
            }),
        )
        .unwrap()["node"]
        .as_i64()
        .unwrap() as i32;

    let cols = [
        TableColumn { node: vis, property: "VisibilityState".into(), lookup: false, unmatched: "Custom".into(), reverse: false },
        TableColumn { node: lk, property: "lookupString".into(), lookup: true, unmatched: "Custom".into(), reverse: true },
    ];

    let rows = vec![vec!["VisibilityState0".into(), "Standard".into()], vec!["Small".into(), "Compact".into()]];

    set_lookup_table(s.doc_mut().unwrap(), "Box", act, &cols, &rows).unwrap();

    let read_rows = |s: &Session| {
        let m = dynamic_block(s.doc().unwrap(), "Box").unwrap();
        let a = m.actions.iter().find(|a| a.node == act).unwrap();
        let ActionKind::Lookup { rows, .. } = &a.kind else {
            panic!("Expected lookup action");
        };
        rows.clone()
    };

    assert!(
        s.execute(
            "bvstate",
            &json!({
                "ops": [
                    {"rename": "Small", "to": "Medium"},
                    {"delete": "Missing"}
                ]
            })
        )
        .is_err()
    );

    assert_eq!(read_rows(&s), rows);

    s.execute(
        "bvstate",
        &json!({
            "rename": "Small", "to": "Medium"
        }),
    )
    .unwrap();

    assert_eq!(read_rows(&s)[1][0], "Medium");

    assert!(s.execute("bvstate", &json!({"delete":"Medium"})).is_err());
    assert_eq!(read_rows(&s)[1][0], "Medium");
    s.execute(
        "bvstate",
        &json!({
            "delete": "Medium","deleteLookupRows":true
        }),
    )
    .unwrap();

    assert_eq!(read_rows(&s), vec![rows[0].clone()]);
}

#[test]
fn dynamic_authoring_rejects_external_targets() {
    let mut s = Session::new();
    let (r, _, i) = boxed(&mut s);
    s.execute("bedit", &json!({"name": "Box"})).unwrap();
    s.execute(
        "bparameter",
        &json!({
            "type": "linear", "start": [0, 0], "end": [10, 0]
        }),
    )
    .unwrap();

    assert!(
        s.execute(
            "baction",
            &json!({
                "parameter": "Distance1", "type": "move",
                "handles": [r, i]
            })
        )
        .is_err()
    );

    assert!(
        s.execute(
            "bparameter",
            &json!({
                "type": "repeat", "angle": 0, "spacing": 20,
                "count": 3, "handles": [r, i]
            })
        )
        .is_err()
    );

    let m = dynamic_block(s.doc().unwrap(), "Box").unwrap();
    assert!(m.actions.is_empty());
    assert!(s.doc().unwrap().model.iter().any(|e| e.handle == h(&r)));
}

#[test]
fn dynamic_repeat_preserves_existing_action_targets() {
    let mut s = Session::new();
    let (r, c, _) = boxed(&mut s);
    s.execute("bedit", &json!({"name": "Box"})).unwrap();

    s.execute(
        "bparameter",
        &json!({
            "type": "linear", "start": [0, 0], "end": [10, 0]
        }),
    )
    .unwrap();

    s.execute(
        "baction",
        &json!({
            "parameter": "Distance1", "type": "move",
            "handles": [r]
        }),
    )
    .unwrap();

    let before = s.doc().unwrap().model.len();

    assert!(
        s.execute(
            "bparameter",
            &json!({
                "type": "repeat", "angle": 0, "spacing": 20,
                "count": 3, "handles": [r]
            })
        )
        .is_err()
    );

    assert_eq!(s.doc().unwrap().model.len(), before);
    assert!(s.doc().unwrap().model.iter().any(|e| e.handle == h(&r)));

    // The existing action's target is now on a locked layer, so ARRAY will leave it alone.
    let d = s.doc_mut().unwrap();
    d.ensure_layer("Locked");
    d.modify_entity(h(&r), |e| e.common.layer = "Locked".into()).unwrap();
    d.layer_mut("Locked").unwrap().locked = true;
    s.execute(
        "bparameter",
        &json!({
            "type": "repeat", "angle": 0, "spacing": 20,
            "count": 3, "handles": [r, c]
        }),
    )
    .unwrap();

    let m = dynamic_block(s.doc().unwrap(), "Box").unwrap();
    assert_eq!(m.actions[0].selection, vec![h(&r)]);
    assert!(s.doc().unwrap().model.iter().any(|e| e.handle == h(&r)));
}

#[test]
fn bsaveas_preserves_parameters_without_geometry() {
    let mut s = Session::new();
    boxed(&mut s);
    s.execute("bedit", &json!({"name": "Box"})).unwrap();

    let handles: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();

    s.execute("erase", &json!({"handles": handles})).unwrap();
    assert!(s.doc().unwrap().model.is_empty());

    s.execute(
        "bparameter",
        &json!({
            "type": "linear",
            "start": [0, 0],
            "end": [10, 0]
        }),
    )
    .unwrap();

    s.execute("bsave", &json!({})).unwrap();
    s.execute("bsaveas", &json!({"name": "EmptyDynamicCopy"})).unwrap();

    let check = |s: &Session| {
        let d = s.doc().unwrap();
        let m = dynamic_block(d, "EmptyDynamicCopy").expect("The copied block must retain its dynamic graph");
        assert_eq!(m.parameters.len(), 1);
        assert!(matches!(m.parameters[0].kind, ParameterKind::Linear { .. }));
    };

    check(&s);

    let st = s.state().unwrap();
    assert_eq!(st.block_edit.as_ref().unwrap().marks(&st.doc).len(), 1);

    s.execute("bsave", &json!({})).unwrap();
    check(&s);

    s.execute("bclose", &json!({})).unwrap();
    check(&s);

    let original = dynamic_block(s.doc().unwrap(), "Box").unwrap();
    assert_eq!(original.parameters.len(), 1);
}

#[test]
fn visibility_mode_keeps_a_saved_block_clean_and_rejects_bad_options() {
    let mut s = Session::new();
    let (r, _, _) = boxed(&mut s);
    s.execute("bedit", &json!({"name":"Box"})).unwrap();
    s.execute("bparameter", &json!({"type":"visibility","at":[0,6]})).unwrap();
    s.execute("bvstate", &json!({"new":"Hid","visibility":"hide"})).unwrap();
    let result = s.execute("bvshow", &json!({"handles":[r,r]})).unwrap();
    assert_eq!(result["shown"], 1);
    s.execute("bsave", &json!({})).unwrap();
    for p in [json!({"set":17}), json!({"new":"A","visibility":false}), json!({"ops":[{"new":"Shown"},{"delete":"Missing"}]})] {
        assert!(s.execute("bvstate", &p).is_err());
        assert!(!s.state().unwrap().block_unsaved());
    }
    s.execute("bvstate", &json!({"set":"Hid"})).unwrap();
    assert!(!s.state().unwrap().block_unsaved());
}
