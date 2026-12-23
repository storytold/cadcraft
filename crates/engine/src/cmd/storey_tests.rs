use cadcraft_doc::{EntityKind, Handle, Space, StoreyView};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::Session;
use crate::snap::{self, mode};

fn h(r: &Value) -> Handle {
    let s = r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap();
    Handle::parse_hex(s).unwrap()
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Handle {
    h(&s.execute("line", &json!({ "points": [a, b] })).unwrap())
}

fn storey_of(s: &Session, h: Handle) -> Option<u32> {
    s.doc().unwrap().entity(h).and_then(|e| e.common.storey())
}

fn id_of(s: &Session, name: &str) -> u32 {
    s.doc().unwrap().storeys.by_name(name).unwrap().id
}

fn view(s: &Session, h: Handle) -> StoreyView {
    let d = s.doc().unwrap();
    d.storey_view(d.entity(h).unwrap())
}

/// EG with a wall line, OG1 above it (current) with its own line.
fn building() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    let eg = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.new", &json!({ "name": "OG1" })).unwrap();
    let og = line(&mut s, [0.0, 5.0], [10.0, 5.0]);
    (s, eg, og)
}

fn dump(s: &Session) -> String {
    format!("{:?}", s.doc().unwrap().model.iter().map(|e| (e.handle, e.common.clone(), e.kind.clone())).collect::<Vec<_>>())
}

#[test]
fn the_first_storey_takes_the_drawing_and_new_objects_land_on_the_current_one() {
    let (s, eg, og) = building();
    assert_eq!(storey_of(&s, eg), Some(id_of(&s, "EG")), "drawn before storeys: the first storey");
    assert_eq!(storey_of(&s, og), Some(id_of(&s, "OG1")));
    assert_eq!(view(&s, eg), StoreyView::Hidden);
    assert_eq!(view(&s, og), StoreyView::Current);
    let list = s.doc().unwrap().storeys.list.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    assert_eq!(list, ["EG", "OG1"], "a new storey goes above the current one");
}

#[test]
fn switching_storeys_shows_one_at_a_time_and_clears_the_selection() {
    let (mut s, eg, og) = building();
    s.set_selection(vec![og]);
    s.execute("storey.down", &json!({})).unwrap();
    assert!(s.selection().is_empty());
    assert_eq!(view(&s, eg), StoreyView::Current);
    assert_eq!(view(&s, og), StoreyView::Hidden);
    let r = s.execute("storey.down", &json!({})).unwrap();
    assert!(r["message"].as_str().unwrap().contains("bottom"));
    s.execute("storey.current", &json!({ "name": "og1" })).unwrap();
    assert_eq!(view(&s, og), StoreyView::Current, "names match without case");
}

#[test]
fn layers_switch_on_every_storey() {
    let (mut s, eg, og) = building();
    s.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
    s.execute("laymch", &json!({ "handles": [og.hex()], "layer": "Walls" })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("laymch", &json!({ "handles": [eg.hex()], "layer": "Walls" })).unwrap();
    s.execute("layer.set", &json!({ "name": "Walls", "on": false })).unwrap();
    let d = s.doc().unwrap();
    assert!(!d.is_visible(d.entity(eg).unwrap()), "walls off on EG");
    s.execute("storey.up", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(!d.is_visible(d.entity(og).unwrap()), "and on OG1, without switching anything per storey");
}

#[test]
fn objects_of_other_storeys_are_out_of_reach_of_commands() {
    let (mut s, eg, _) = building();
    let before = dump(&s);
    for (cmd, p) in [
        ("erase", json!({ "handles": [eg.hex()] })),
        ("move", json!({ "handles": [eg.hex()], "delta": [1, 1] })),
        ("rotate", json!({ "handles": [eg.hex()], "base": [0, 0], "angle": 90 })),
        ("laymch", json!({ "handles": [eg.hex()], "layer": "0" })),
        ("storeymove", json!({ "handles": [eg.hex()], "to": "OG1" })),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd} on an object of another storey");
    }
    assert_eq!(dump(&s), before, "nothing changed");
    // From the selection they are dropped (a stale selection, a script's pickfirst).
    s.set_selection(vec![eg]);
    s.execute("erase", &json!({})).unwrap();
    assert_eq!(dump(&s), before);
}

#[test]
fn select_all_and_windows_see_the_current_storey_only() {
    let (mut s, eg, og) = building();
    s.execute("selectall", &json!({})).unwrap();
    assert_eq!(s.selection(), vec![og]);
    let d = s.doc().unwrap();
    let w = crate::select::select_window(d, &Space::Model, cadcraft_geom::Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(11.0, 6.0)), false);
    assert_eq!(w, vec![og]);
    assert!(!w.contains(&eg));
}

#[test]
fn drawing_wide_layer_commands_reach_every_storey() {
    let (mut s, eg, og) = building();
    s.execute("layer.new", &json!({ "name": "Old" })).unwrap();
    s.execute("laymch", &json!({ "handles": [og.hex()], "layer": "Old" })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("laymch", &json!({ "handles": [eg.hex()], "layer": "Old" })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    // Renaming a layer renames it on every storey.
    s.execute("layer.set", &json!({ "name": "Old", "newName": "Walls" })).unwrap();
    let layer = |s: &Session, h| s.doc().unwrap().entity(h).unwrap().common.layer.clone();
    assert_eq!(layer(&s, eg), "Walls");
    assert_eq!(layer(&s, og), "Walls");
    // Merging layers too.
    s.execute("laymrg", &json!({ "from": ["Walls"], "to": "0" })).unwrap();
    assert_eq!(layer(&s, eg), "0");
}

#[test]
fn style_renames_reach_every_storey() {
    let (mut s, _, _) = building();
    s.execute("style", &json!({ "name": "Notes", "current": false })).unwrap();
    s.execute("dimstyle", &json!({ "name": "DS", "current": false })).unwrap();
    // Text and dimension on EG, renamed from OG1.
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("style.current", &json!({ "name": "Notes" })).unwrap();
    s.execute("dimstyle.current", &json!({ "name": "DS" })).unwrap();
    let t = h(&s.execute("text", &json!({ "at": [0, 2], "height": 0.25, "text": "X" })).unwrap());
    let d = h(&s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap());
    s.execute("style.current", &json!({ "name": "Standard" })).unwrap();
    s.execute("dimstyle.current", &json!({ "name": "Standard" })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    s.execute("style.rename", &json!({ "from": "Notes", "to": "Labels" })).unwrap();
    s.execute("dimstyle.rename", &json!({ "from": "DS", "to": "DS2" })).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.text_style("Labels").is_some() && doc.dim_style("DS2").is_some(), "the renames stand");
    assert!(matches!(dim(&s, t), EntityKind::Text(x) if x.style == "Labels"), "the text on EG follows");
    assert!(matches!(dim(&s, d), EntityKind::Dimension(x) if x.style == "DS2"), "the dimension on EG follows");
}

#[test]
fn the_guard_takes_back_a_command_that_reaches_another_storey() {
    let (mut s, eg, og) = building();
    let before = dump(&s);
    // Simulate a command with a bug: it moves an object of another storey.
    let doc_before = s.state().unwrap().doc.clone();
    s.doc_mut().unwrap().modify_entity(eg, |e| e.kind.transform(&cadcraft_geom::Mat3::translate(Vec2::new(3.0, 0.0)))).unwrap();
    let m = super::guard(&mut s, &doc_before, &[og], None, "move");
    assert!(m.unwrap().contains("current storey"));
    assert_eq!(dump(&s), before, "taken back");
    assert_eq!(s.selection(), vec![og], "and what was selected is again");
    // A drawing-wide command may.
    s.doc_mut().unwrap().modify_entity(eg, |e| e.common.layer = "0".into()).unwrap();
    let doc_before = s.state().unwrap().doc.clone();
    s.doc_mut().unwrap().modify_entity(eg, |e| e.common.color = cadcraft_color::Color::Index(1)).unwrap();
    assert!(super::guard(&mut s, &doc_before, &[og], None, "laymrg").is_none());
}

#[test]
fn ghost_is_drawn_beneath_in_its_colour_snapped_to_and_never_selected() {
    let (mut s, eg, og) = building();
    s.execute("storey.ghost", &json!({ "name": "EG", "color": "#c8b48c" })).unwrap();
    assert_eq!(view(&s, eg), StoreyView::Ghost);
    let d = s.doc().unwrap();
    assert!(d.is_ghost(d.entity(eg).unwrap()));
    assert!(!d.is_visible(d.entity(eg).unwrap()));
    // Snaps to its end point.
    let hit = snap::osnap(d, &Space::Model, Vec2::new(10.05, 0.0), 0.5, mode::END, None, false).unwrap();
    assert!(hit.point.near(Vec2::new(10.0, 0.0), 1e-9));
    // Not picked or selected.
    assert_eq!(crate::select::pick(d, &Space::Model, Vec2::new(5.0, 0.0), 0.5), None);
    // Drawn first, in the ghost colour; the current storey after it in its own.
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    let first = list.prims.first().unwrap();
    assert_eq!(first.handle, eg);
    assert_eq!(first.color, cadcraft_color::Rgb(0xc8, 0xb4, 0x8c));
    assert!(list.prims.iter().any(|p| p.handle == og && p.color != first.color));
    // Never plotted.
    let plot = cadcraft_render::build_plot(d, &Space::Model, &cadcraft_render::Options::default());
    assert!(plot.prims.iter().all(|p| p.handle != eg));
    // Off again.
    s.execute("storey.ghost", &json!({ "name": null })).unwrap();
    assert_eq!(view(&s, eg), StoreyView::Hidden);
    assert!(s.execute("storey.ghost", &json!({ "name": "OG1" })).is_err(), "not the current storey");
}

#[test]
fn drawing_on_the_ghost_ends_on_the_current_storey() {
    let (mut s, eg, _) = building();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    // A line snapped to the ghost's end point.
    let d = s.doc().unwrap();
    let p = snap::osnap(d, &Space::Model, Vec2::new(9.9, 0.1), 0.5, mode::END, None, false).unwrap().point;
    let new = line(&mut s, [p.x, p.y], [10.0, 5.0]);
    assert_eq!(storey_of(&s, new), Some(id_of(&s, "OG1")));
    assert_eq!(storey_of(&s, eg), Some(id_of(&s, "EG")));
}

#[test]
fn storeycopy_copies_in_place_and_storeymove_moves() {
    let (mut s, _, og) = building();
    s.execute("storey.new", &json!({ "name": "DG" })).unwrap();
    s.execute("storey.current", &json!({ "name": "OG1" })).unwrap();
    let r = s.execute("storeycopy", &json!({ "handles": [og.hex()], "to": ["EG", "DG"] })).unwrap();
    let copies: Vec<Handle> = r["handles"].as_array().unwrap().iter().map(|v| Handle::parse_hex(v.as_str().unwrap()).unwrap()).collect();
    assert_eq!(copies.len(), 2);
    let kind = |s: &Session, h| s.doc().unwrap().entity(h).unwrap().kind.clone();
    for c in &copies {
        assert_eq!(kind(&s, *c), kind(&s, og), "same place");
    }
    assert_eq!(storey_of(&s, copies[0]), Some(id_of(&s, "EG")));
    assert_eq!(storey_of(&s, copies[1]), Some(id_of(&s, "DG")));
    s.execute("storeymove", &json!({ "handles": [og.hex()], "to": "DG" })).unwrap();
    assert_eq!(storey_of(&s, og), Some(id_of(&s, "DG")));
    assert_eq!(view(&s, og), StoreyView::Hidden);
    // Undo brings it back to OG1 and stays on the storey being looked at.
    s.undo().unwrap();
    assert_eq!(storey_of(&s, og), Some(id_of(&s, "OG1")));
    assert_eq!(s.doc().unwrap().storeys.current, id_of(&s, "OG1"));
}

#[test]
fn paste_and_explode_land_on_the_current_storey() {
    let (mut s, eg, og) = building();
    s.execute("copyclip", &json!({ "handles": [og.hex()] })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("pasteclip", &json!({})).unwrap();
    let pasted = s.doc().unwrap().model.last().unwrap().handle;
    assert_eq!(storey_of(&s, pasted), Some(id_of(&s, "EG")), "pasted where it is pasted, not where it was copied");
    // A block made on EG, exploded on OG1: the parts come out on OG1.
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [eg.hex()], "keep": "delete" })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    let ins = h(&s.execute("insert", &json!({ "name": "B", "at": [0, 20] })).unwrap());
    s.execute("explode", &json!({ "handles": [ins.hex()] })).unwrap();
    let part = s.doc().unwrap().model.last().unwrap().clone();
    assert!(matches!(part.kind, EntityKind::Line(_)));
    assert_eq!(part.common.storey(), Some(id_of(&s, "OG1")));
    assert_eq!(view(&s, part.handle), StoreyView::Current);
}

#[test]
fn a_block_shows_whole_wherever_it_was_made() {
    let (mut s, eg, _) = building();
    // The block's contents keep the storey they were drawn on in their xdata; they show with the
    // reference all the same.
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [eg.hex()], "keep": "delete" })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    let ins = h(&s.execute("insert", &json!({ "name": "B", "at": [0, 20] })).unwrap());
    let d = s.doc().unwrap();
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    assert!(list.prims.iter().any(|p| p.handle == ins), "the block's line is drawn");
}

#[test]
fn rename_order_and_delete() {
    let (mut s, _, og) = building();
    s.execute("storey.rename", &json!({ "name": "OG1", "newName": "1. OG" })).unwrap();
    assert!(s.execute("storey.rename", &json!({ "name": "EG", "newName": "1. og" })).is_err(), "names are unique without case");
    s.execute("storey.new", &json!({ "name": "UG", "below": true, "current": false })).unwrap();
    let names = |s: &Session| s.doc().unwrap().storeys.list.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["EG", "UG", "1. OG"], "below the current storey");
    s.execute("storey.order", &json!({ "name": "UG", "index": 0 })).unwrap();
    assert_eq!(names(&s), ["UG", "EG", "1. OG"]);
    assert!(s.execute("storey.delete", &json!({ "name": "1. OG" })).is_err(), "not empty");
    s.execute("storey.delete", &json!({ "name": "UG" })).unwrap();
    assert_eq!(names(&s), ["EG", "1. OG"]);
    assert_eq!(storey_of(&s, og), Some(id_of(&s, "1. OG")), "ids are stable");
    assert!(s.execute("storey.new", &json!({ "name": "  " })).is_err());
    assert!(s.execute("storey.new", &json!({ "name": "EG" })).is_err());
}

#[test]
fn deleting_the_last_storey_turns_storeys_off() {
    let mut s = Session::new();
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    let l = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    s.execute("erase", &json!({ "handles": [l.hex()] })).unwrap();
    s.execute("storey.delete", &json!({ "name": "EG" })).unwrap();
    assert!(!s.doc().unwrap().storeys.active());
    let l = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    assert_eq!(storey_of(&s, l), None, "no storeys, no storey xdata");
}

#[test]
fn typed_storey_command() {
    let mut s = Session::new();
    s.cmdline("storey").unwrap();
    s.cmdline("new").unwrap();
    s.cmdline("EG").unwrap();
    s.cmdline("n").unwrap();
    s.cmdline("OG1").unwrap();
    s.cmdline("ghost").unwrap();
    s.cmdline("EG").unwrap();
    let eg = id_of(&s, "EG");
    assert_eq!(s.doc().unwrap().ghost_storey, Some(eg));
    s.cmdline("EG").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    let d = s.doc().unwrap();
    assert_eq!(d.storeys.list.len(), 2);
    assert_eq!(d.storeys.current, eg, "a storey name makes it current");
    assert_eq!(d.ghost_storey, None, "going to the ghost storey ends the ghost");
    // The new storeys are undoable, switching is not.
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().storeys.list.len(), 1);
}

#[test]
fn typed_storeycopy_asks_for_objects_then_the_storey() {
    let (mut s, _, og) = building();
    s.cmdline("storeycopy").unwrap();
    s.input(crate::Input::Pick(vec![og])).unwrap();
    s.input(crate::Input::Enter).unwrap();
    s.cmdline("EG").unwrap();
    assert!(s.running.is_none());
    let copy = s.doc().unwrap().model.last().unwrap().clone();
    assert_ne!(copy.handle, og);
    assert_eq!(copy.common.storey(), Some(id_of(&s, "EG")));
}

// ---------------- round 1 of the review ----------------

fn dim(s: &Session, h: Handle) -> EntityKind {
    s.doc().unwrap().entity(h).unwrap().kind.clone()
}

#[test]
fn a_dimension_on_another_storey_does_not_follow_its_source() {
    // The associative pass ran after the guard: moving a line on EG changed its dimension on OG1.
    let (mut s, eg, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    let d = h(&s.execute("dimlinear", &json!({ "object": eg.hex(), "at": [5, -3] })).unwrap());
    assert!(matches!(dim(&s, d), EntityKind::Dimension(ref x) if !x.assoc.is_empty()), "associative");
    s.execute("storeymove", &json!({ "handles": [d.hex()], "to": "OG1" })).unwrap();
    let before = dim(&s, d);
    s.execute("move", &json!({ "handles": [eg.hex()], "delta": [0, 2] })).unwrap();
    assert_eq!(dim(&s, d), before, "the dimension on OG1 waits");
    let EntityKind::Line(l) = dim(&s, eg) else { panic!("a line") };
    assert!((l.a.y - 2.0).abs() < 1e-9, "the line on EG moved");
}

#[test]
fn storeymove_cuts_constraints_between_storeys() {
    let (mut s, _, og) = building();
    let other = line(&mut s, [0.0, 8.0], [10.0, 9.0]);
    s.execute("geomconstraint", &json!({ "type": "parallel", "h1": og.hex(), "h2": other.hex() })).unwrap();
    assert_eq!(s.doc().unwrap().constraints.len(), 1);
    let r = s.execute("storeymove", &json!({ "handles": [other.hex()], "to": "EG" })).unwrap();
    assert!(r["message"].as_str().unwrap().contains("1 constraint"));
    assert!(s.doc().unwrap().constraints.is_empty());
    // Rotating the line left on OG1 can't turn the one on EG now.
    s.execute("rotate", &json!({ "handles": [og.hex()], "base": [0, 5], "angle": 30 })).unwrap();
}

#[test]
fn going_to_the_ghost_storey_ends_the_ghost() {
    let (mut s, _, _) = building();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, None);
    // Undo of a new storey falls back to a current storey that was the ghost.
    s.execute("storey.new", &json!({ "name": "DG" })).unwrap();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.undo().unwrap();
    let d = s.doc().unwrap();
    assert_ne!(d.ghost_storey, Some(d.storeys.current));
}

#[test]
fn storeycopy_never_copies_onto_the_current_storey() {
    let (mut s, _, og) = building();
    let n = s.doc().unwrap().model.len();
    assert!(s.execute("storeycopy", &json!({ "handles": [og.hex()], "to": "OG1" })).is_err());
    s.execute("storeycopy", &json!({ "handles": [og.hex()], "to": ["OG1", "EG"] })).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), n + 1, "only the copy on EG");
}

#[test]
fn last_and_the_selection_skip_other_storeys() {
    let (mut s, _, og) = building();
    s.execute("storeycopy", &json!({ "handles": [og.hex()], "to": "EG" })).unwrap();
    // LAST would have picked the copy on EG, the newest object.
    s.cmdline("erase").unwrap();
    s.cmdline("l").unwrap();
    s.cmdline("").unwrap();
    assert!(s.doc().unwrap().entity(og).is_none(), "LAST is the last object of the current storey");
    let hidden = s.doc().unwrap().model.last().unwrap().handle;
    s.set_selection(vec![hidden]);
    assert!(s.selection().is_empty());
}

#[test]
fn purge_leaves_degenerate_objects_of_other_storeys() {
    let (mut s, _, _) = building();
    // Zero-length lines as a damaged file brings them (LINE itself refuses them).
    let zero = |s: &mut Session, storey: &str, x: f64| {
        let id = id_of(s, storey);
        let mut c = cadcraft_doc::Common::default();
        c.set_storey(Some(id));
        let p = cadcraft_geom::Vec3::new(x, x, 0.0);
        s.doc_mut().unwrap().add(&Space::Model, c, EntityKind::Line(cadcraft_doc::Line { a: p, b: p })).unwrap()
    };
    let dot = zero(&mut s, "EG", 3.0);
    let here = zero(&mut s, "OG1", 4.0);
    s.execute("purge", &json!({ "type": "zerolength" })).unwrap();
    assert!(s.doc().unwrap().entity(dot).is_some(), "EG's zero-length line stays");
    assert!(s.doc().unwrap().entity(here).is_none());
}

#[test]
fn a_new_storey_does_not_take_objects_without_one() {
    let (mut s, eg, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    // An object another program added: no storey.
    s.doc_mut().unwrap().modify_entity(eg, |e| e.common.set_storey(None)).unwrap();
    s.execute("storey.new", &json!({ "name": "Zwischen" })).unwrap();
    assert_eq!(storey_of(&s, eg), Some(id_of(&s, "EG")), "it stays on the storey it was drawn on");
}

#[test]
fn opening_a_drawing_settles_objects_without_a_storey() {
    let (s0, eg, _) = building();
    let mut d = s0.doc().unwrap().clone();
    d.model.modify(eg, |e| e.common.set_storey(None));
    let mut s = Session::new();
    s.open_drawing(d, "x", None);
    assert_eq!(storey_of(&s, eg), Some(id_of(&s, "OG1")), "the storey it was saved on");
    assert!(!s.state().unwrap().is_dirty());
}

#[test]
fn the_clipboard_preview_shows_objects_copied_on_another_storey() {
    let (mut s, eg, _) = building();
    let d = s.doc().unwrap();
    let e = d.entity(eg).unwrap().as_ref().clone();
    // A loose copy of an object of another storey (the clipboard holds such copies).
    let list = cadcraft_render::build_entities(d, [&e], &cadcraft_render::Options::default());
    assert!(!list.prims.is_empty());
    let _ = &mut s;
}

#[test]
fn the_drawing_wide_list_names_real_commands() {
    for id in super::DRAWING_WIDE {
        assert!(crate::cmd::find_command(id).is_some(), "{id}");
    }
}

// ---------------- round 2 of the review ----------------

fn assoc(s: &Session, h: Handle) -> Vec<cadcraft_doc::DimAssoc> {
    match dim(s, h) {
        EntityKind::Dimension(d) => d.assoc,
        k => panic!("not a dimension: {k:?}"),
    }
}

#[test]
fn storeycopy_relinks_copies_to_copies_and_drops_the_rest() {
    let (mut s, _, og) = building();
    let d = h(&s.execute("dimlinear", &json!({ "object": og.hex(), "at": [5, 8] })).unwrap());
    assert!(!assoc(&s, d).is_empty());
    // Line and dimension together: the copied dimension follows the copied line.
    let r = s.execute("storeycopy", &json!({ "handles": [og.hex(), d.hex()], "to": "EG" })).unwrap();
    let copies: Vec<Handle> = r["handles"].as_array().unwrap().iter().map(|v| Handle::parse_hex(v.as_str().unwrap()).unwrap()).collect();
    let (line_copy, dim_copy) = (copies[0], copies[1]);
    assert!(assoc(&s, dim_copy).iter().all(|a| a.handle == line_copy), "points at the copied line");
    // The dimension alone: no link back to OG1.
    let r = s.execute("storeycopy", &json!({ "handles": [d.hex()], "to": "EG" })).unwrap();
    let alone = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    assert!(assoc(&s, alone).is_empty());
}

#[test]
fn a_dimension_on_the_ghost_is_not_associative_to_it() {
    let (mut s, eg, _) = building();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    let d = h(&s.execute("dimlinear", &json!({ "object": eg.hex(), "at": [5, -3] })).unwrap());
    assert!(assoc(&s, d).is_empty(), "measured from the ghost, not tied to it");
    assert_eq!(storey_of(&s, d), Some(id_of(&s, "OG1")));
}

#[test]
fn storeymove_of_a_dimension_cuts_its_links() {
    let (mut s, _, og) = building();
    let d = h(&s.execute("dimlinear", &json!({ "object": og.hex(), "at": [5, 8] })).unwrap());
    s.execute("storeymove", &json!({ "handles": [d.hex()], "to": "EG" })).unwrap();
    assert!(assoc(&s, d).is_empty());
    // And the other way: the line moves, the dimension stays.
    let d2 = h(&s.execute("dimlinear", &json!({ "object": og.hex(), "at": [5, 9] })).unwrap());
    s.execute("storeymove", &json!({ "handles": [og.hex()], "to": "EG" })).unwrap();
    assert!(assoc(&s, d2).is_empty());
}

#[test]
fn previous_selection_leaves_out_other_storeys() {
    let (mut s, eg, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    s.set_selection(vec![eg]);
    s.execute("move", &json!({ "delta": [0, 0] })).unwrap();
    s.remember_selection(&[eg]);
    s.execute("storey.up", &json!({})).unwrap();
    let before = dim(&s, eg);
    s.cmdline("move").unwrap();
    s.cmdline("p").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "nothing selected, the command ends");
    assert_eq!(dim(&s, eg), before);
}

// ---------------- round 3 of the review ----------------

/// A dimension on EG associative to a line on OG1, as a file edited elsewhere can bring it.
fn cross_linked_dimension(s: &mut Session, eg_line: Handle, og_line: Handle) -> Handle {
    s.execute("storey.down", &json!({})).unwrap();
    let d = h(&s.execute("dimlinear", &json!({ "object": eg_line.hex(), "at": [5, -3] })).unwrap());
    s.execute("storey.up", &json!({})).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(d, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.assoc.iter_mut().for_each(|a| a.handle = og_line);
            }
        })
        .unwrap();
    d
}

#[test]
fn an_untouched_neighbour_on_another_storey_keeps_its_links() {
    let (mut s, eg, og) = building();
    let d = cross_linked_dimension(&mut s, eg, og);
    let before = dim(&s, d);
    // A line drawn on OG1 lands in the chunk the EG dimension is in.
    line(&mut s, [0.0, 20.0], [5.0, 20.0]);
    assert_eq!(dim(&s, d), before, "the guard does not touch objects the command left alone");
}

#[test]
fn opening_a_drawing_cuts_links_between_storeys() {
    let (mut s0, eg, og) = building();
    let d = cross_linked_dimension(&mut s0, eg, og);
    let drawing = s0.doc().unwrap().clone();
    let mut s = Session::new();
    s.open_drawing(drawing, "x", None);
    assert!(assoc(&s, d).is_empty());
}

#[test]
fn typed_layer_rename_reaches_every_storey() {
    let (mut s, eg, og) = building();
    s.execute("layer.new", &json!({ "name": "Old" })).unwrap();
    s.execute("laymch", &json!({ "handles": [og.hex()], "layer": "Old" })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("laymch", &json!({ "handles": [eg.hex()], "layer": "Old" })).unwrap();
    for line in ["-layer", "rename", "Old", "Walls", ""] {
        s.cmdline(line).unwrap();
    }
    assert!(s.running.is_none());
    let layer = |s: &Session, h| s.doc().unwrap().entity(h).unwrap().common.layer.clone();
    assert_eq!(layer(&s, og), "Walls", "renamed on OG1 too, not taken back");
    assert_eq!(layer(&s, eg), "Walls");
}

#[test]
fn storeycopy_with_a_handle_twice_copies_it_once() {
    let (mut s, _, og) = building();
    let n = s.doc().unwrap().model.len();
    s.execute("storeycopy", &json!({ "handles": [og.hex(), og.hex()], "to": "EG" })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.model.len(), n + 1);
    let mut hs: Vec<Handle> = d.model.iter().map(|e| e.handle).collect();
    hs.sort();
    hs.dedup();
    assert_eq!(hs.len(), d.model.len(), "no handle twice");
}

#[test]
fn the_last_storey_goes_with_its_objects_kept() {
    let mut s = Session::new();
    let l = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.delete", &json!({ "name": "EG" })).unwrap();
    let d = s.doc().unwrap();
    assert!(!d.storeys.active());
    assert!(d.entity(l).is_some_and(|e| e.common.storey().is_none() && d.is_visible(e)));
}

// ---------------- the ghost from the keyboard ----------------

#[test]
fn ghost_toggle_remembers_the_last_ghost_and_starts_below() {
    let (mut s, _, _) = building();
    s.execute("storey.new", &json!({ "name": "DG" })).unwrap();
    let ghost = |s: &Session| s.doc().unwrap().ghost_storey;
    // Nothing chosen yet: the storey below the current one (DG → OG1).
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    assert_eq!(ghost(&s), Some(id_of(&s, "OG1")));
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    assert_eq!(ghost(&s), None);
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    assert_eq!(ghost(&s), Some(id_of(&s, "EG")), "the last ghost comes back");
    // From the bottom storey: the one above.
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    assert_ne!(ghost(&s), Some(id_of(&s, "EG")), "never the current storey");
    assert!(ghost(&s).is_some());
}

#[test]
fn ghost_steps_past_the_current_storey() {
    let (mut s, _, _) = building();
    s.execute("storey.new", &json!({ "name": "DG" })).unwrap();
    s.execute("storey.current", &json!({ "name": "OG1" })).unwrap();
    let ghost = |s: &Session| s.doc().unwrap().ghost_storey;
    s.execute("storey.ghost.down", &json!({})).unwrap();
    assert_eq!(ghost(&s), Some(id_of(&s, "EG")), "from no ghost: next to the current storey");
    s.execute("storey.ghost.up", &json!({})).unwrap();
    assert_eq!(ghost(&s), Some(id_of(&s, "DG")), "over OG1, the current storey");
    let r = s.execute("storey.ghost.up", &json!({})).unwrap();
    assert!(r["message"].as_str().unwrap().contains("top"));
    assert_eq!(ghost(&s), Some(id_of(&s, "DG")));
}

// ---------------- start setup and numbers ----------------

/// A building's setup with names of its own.
fn floors() -> cadcraft_doc::StoreyTemplate {
    cadcraft_doc::StoreyTemplate { names: ["DG", "2.OG", "1.OG", "EG", "1.UG", "2.UG"].map(String::from).to_vec(), start: "EG".into() }
}

#[test]
fn a_session_without_a_setup_gives_no_drawing_storeys() {
    let mut s = Session::new();
    s.execute("new", &json!({ "metric": true })).unwrap();
    assert!(!s.doc().unwrap().storeys.active());
    s.open_drawing(cadcraft_doc::Drawing::new_metric(), "plain", None);
    line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    let d = s.doc().unwrap();
    assert!(!d.storeys.active());
    assert!(d.model.iter().all(|e| e.common.xdata.is_empty()), "nothing is written to the objects either");
}

#[test]
fn new_and_foreign_drawings_get_the_setup_on_the_start_storey() {
    let mut s = Session::new();
    s.storey_template = Some(floors());
    s.execute("new", &json!({ "metric": true })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.storeys.list.len(), 6);
    assert_eq!(d.storeys.current_storey().map(|x| x.name.as_str()), Some("EG"));
    assert!(!s.state().unwrap().is_dirty(), "a fresh drawing with its setup is not a change");
    // Another office's drawing, no storeys: everything on EG.
    let mut foreign = cadcraft_doc::Drawing::new_metric();
    let l = foreign
        .add(
            &Space::Model,
            cadcraft_doc::Common::default(),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(1.0, 0.0, 0.0) }),
        )
        .unwrap();
    s.open_drawing(foreign, "fremd", None);
    let d = s.doc().unwrap();
    assert_eq!(d.entity(l).and_then(|e| d.storey_of(e)), Some(d.storeys.home));
    assert_eq!(d.storeys.current, d.storeys.home);
}

#[test]
fn own_drawings_open_on_their_start_storey() {
    let mut s0 = Session::new();
    s0.storey_template = Some(floors());
    s0.execute("new", &json!({})).unwrap();
    s0.execute("storey.current", &json!({ "name": "2" })).unwrap();
    assert_eq!(s0.doc().unwrap().storeys.current_storey().map(|x| x.name.as_str()), Some("2.OG"), "by number");
    let saved = s0.doc().unwrap().clone();
    let mut s = Session::new();
    s.open_drawing(saved, "eigen", None);
    assert_eq!(s.doc().unwrap().storeys.current_storey().map(|x| x.name.as_str()), Some("EG"));
}

#[test]
fn the_start_storey_is_number_zero() {
    let (mut s, _, _) = building();
    // The list runs bottom to top: EG, OG1.
    let r = s.execute("storey", &json!({})).unwrap();
    assert_eq!(r["storeys"][0]["number"], 0, "the bottom storey is 0 as long as no start is set");
    assert_eq!(r["storeys"][1]["number"], 1);
    s.execute("storey.home", &json!({ "name": "OG1" })).unwrap();
    let r = s.execute("storey", &json!({})).unwrap();
    assert_eq!(r["storeys"][1]["number"], 0);
    assert_eq!(r["storeys"][0]["number"], -1);
    assert_eq!(r["storeys"][1]["start"], true);
    s.execute("storey.current", &json!({ "name": "-1" })).unwrap();
    assert_eq!(s.doc().unwrap().storeys.current_storey().map(|x| x.name.as_str()), Some("EG"));
}

#[test]
fn storeys_from_setup_on_a_drawing_without_them() {
    let mut s = Session::new();
    let l = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    s.execute("storey.template", &json!({ "names": ["Drawing", "Blueprint 1", "Blueprint 2"], "start": "Drawing" })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.storeys.list.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Blueprint 2", "Blueprint 1", "Drawing"]);
    assert_eq!(storey_of(&s, l), Some(id_of(&s, "Drawing")));
    assert!(s.execute("storey.template", &json!({})).is_err(), "not twice");
}

#[test]
fn blueprint_without_hatches_shows_and_snaps_hatches_of_the_current_storey_only() {
    let (mut s, _, _) = building();
    // A hatched rectangle on EG (its outline erased: only the hatch is left there).
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    let r = s.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 5] })).unwrap();
    let r = r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap().to_string();
    s.execute("hatch", &json!({ "handles": [r] })).unwrap();
    s.execute("erase", &json!({ "handles": [r] })).unwrap();
    let hatch = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle).expect("a hatch");
    s.execute("storey.current", &json!({ "name": "OG1" })).unwrap();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    let modes = mode::END | mode::HATCH;
    let snaps = |s: &Session| snap::osnap(s.doc().unwrap(), &Space::Model, Vec2::new(30.05, 5.0), 0.5, modes, None, false).is_some();
    assert_eq!(view(&s, hatch), StoreyView::Ghost);
    assert!(snaps(&s), "with hatches, the blueprint's hatch outline snaps (OSNAPHATCH)");
    std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc).ghost_hatches = false;
    assert_eq!(view(&s, hatch), StoreyView::Hidden);
    assert!(!snaps(&s), "a hatch not shown is not snapped to");
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    assert!(list.prims.iter().all(|p| p.handle != hatch));
}

#[test]
fn blueprint_without_hatches_does_not_snap_hatches_inside_blocks_or_dimensions() {
    let (mut s, _, _) = building();
    // On EG: a hatch kept only in a block definition, shown through a dimension whose block is
    // that definition.
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    let r = h(&s.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 5] })).unwrap());
    s.execute("hatch", &json!({ "handles": [r.hex()] })).unwrap();
    s.execute("erase", &json!({ "handles": [r.hex()] })).unwrap();
    let hatch = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle).expect("a hatch");
    s.execute("block", &json!({ "name": "HB", "base": [0, 0], "handles": [hatch.hex()], "keep": "delete" })).unwrap();
    let dm = h(&s.execute("dimlinear", &json!({ "p1": [20, 0], "p2": [30, 0], "at": [25, 6] })).unwrap());
    let d = std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc);
    d.model.modify(dm, |e| {
        if let EntityKind::Dimension(x) = &mut e.kind {
            x.block = Some("HB".into());
            x.insertion_point = cadcraft_geom::Vec3::default();
        }
    });
    s.execute("storey.current", &json!({ "name": "OG1" })).unwrap();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    let modes = mode::END | mode::HATCH;
    let snaps = |s: &Session| snap::osnap(s.doc().unwrap(), &Space::Model, Vec2::new(30.05, 5.0), 0.5, modes, None, false).is_some();
    assert!(snaps(&s), "with hatches, the hatch in the dimension's block snaps");
    std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc).ghost_hatches = false;
    assert!(!snaps(&s), "a blueprint without hatches: not the hatch in a dimension's block");
}

#[test]
fn a_raster_image_on_the_blueprint_shows_in_the_ghost_colour() {
    use cadcraft_render::raster::{RasterOptions, View, render};
    let (mut s, _, _) = building();
    let eg = id_of(&s, "EG");
    // A white scan on EG, 10 x 10 units right of the lines.
    let d = std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc);
    let mut c = cadcraft_doc::Common::default();
    c.set_storey(Some(eg));
    let img = cadcraft_doc::Image {
        insert: cadcraft_geom::Vec3::new(20.0, 0.0, 0.0),
        u: cadcraft_geom::Vec3::new(10.0, 0.0, 0.0),
        v: cadcraft_geom::Vec3::new(0.0, 10.0, 0.0),
        size: Vec2::new(1.0, 1.0),
        path: "scan.png".into(),
        ..cadcraft_doc::Image::default()
    };
    d.add(&Space::Model, c, EntityKind::Image(img)).unwrap();
    d.rasters.insert("scan.png", std::sync::Arc::new(cadcraft_doc::Raster::new(1, 1, vec![255, 255, 255, 255]).unwrap()));
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    let d = s.doc().unwrap();
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    assert_eq!(list.images.len(), 1, "the blueprint's image is drawn");
    assert_eq!(list.images[0].tint, Some(d.ghost_color), "on screen too (the canvas tints by it)");
    let view = View { center: Vec2::new(25.0, 5.0), scale: 10.0, width: 100, height: 100 };
    let pm = render(&list, &view, &RasterOptions { antialias: false, ..Default::default() }).unwrap();
    let p = pm.pixel(50, 50).unwrap();
    let g = d.ghost_color;
    assert!(
        [p.red(), p.green(), p.blue()].iter().zip([g.0, g.1, g.2]).all(|(a, b)| a.abs_diff(b) <= 2),
        "the white scan shows in the ghost colour, not white: {p:?}"
    );
}

#[test]
fn each_storey_brings_back_its_own_blueprint() {
    let mut s = Session::new();
    s.storey_template = Some(floors());
    s.execute("new", &json!({})).unwrap();
    let ghost = |s: &Session| s.doc().unwrap().ghost_storey.and_then(|g| s.doc().unwrap().storeys.get(g)).map(|g| g.name.clone());
    s.execute("storey.current", &json!({ "name": "2.OG" })).unwrap();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    assert_eq!(ghost(&s), None, "EG can't be its own blueprint, and it had none");
    s.execute("storey.ghost", &json!({ "name": "1.OG" })).unwrap();
    s.execute("storey.current", &json!({ "name": "2.OG" })).unwrap();
    assert_eq!(ghost(&s).as_deref(), Some("EG"), "2.OG brings back EG");
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    assert_eq!(ghost(&s).as_deref(), Some("1.OG"), "EG brings back 1.OG");
    // A storey not visited yet keeps the blueprint shown.
    s.execute("storey.current", &json!({ "name": "DG" })).unwrap();
    assert_eq!(ghost(&s).as_deref(), Some("1.OG"));
    // Off: the blueprint stays as it is.
    std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc).ghost_per_storey = false;
    s.execute("storey.current", &json!({ "name": "2.OG" })).unwrap();
    assert_eq!(ghost(&s).as_deref(), Some("1.OG"));
}

#[test]
fn going_to_a_storey_or_a_blueprint_is_no_change() {
    let (mut s, _, _) = building();
    s.state_mut().unwrap().saved = s.state().unwrap().doc.clone();
    assert!(!s.state().unwrap().is_dirty());
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.ghost", &json!({ "name": "OG1" })).unwrap();
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    assert!(!s.state().unwrap().is_dirty(), "only the view changed");
    // A real change still counts, and stays counted across a switch.
    line(&mut s, [0.0, 9.0], [1.0, 9.0]);
    s.execute("storey.down", &json!({})).unwrap();
    assert!(s.state().unwrap().is_dirty());
}

// ---------------- the Block Editor and REFEDIT ----------------

/// A block of one line, made and inserted on EG, with OG1 current: (session, its reference).
fn block_from_below() -> (Session, Handle) {
    let (mut s, eg, _) = building();
    s.execute("storey.current", &json!({ "name": "EG" })).unwrap();
    s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [eg.hex()] })).unwrap();
    s.execute("storey.current", &json!({ "name": "OG1" })).unwrap();
    let r = h(&s.execute("insert", &json!({ "name": "Door", "at": [50, 0] })).unwrap());
    (s, r)
}

#[test]
fn the_block_editor_shows_a_block_whole_whatever_storey_it_was_drawn_on() {
    let (mut s, _) = block_from_below();
    let before = s.doc().unwrap().storeys.clone();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    let d = s.doc().unwrap();
    assert!(!d.model.is_empty() && d.model.iter().all(|e| d.is_visible(e)));
    let part = d.model.iter().next().unwrap().handle;
    s.execute("move", &json!({ "handles": [part.hex()], "from": [0, 0], "to": [0, 1] })).unwrap();
    assert!(s.execute("storey.new", &json!({ "name": "X" })).is_err(), "a block has no storeys");
    s.execute("bclose", &json!({ "save": true })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.storeys, before, "the drawing keeps its storeys");
    let moved = d.block("Door").unwrap().entities.iter().next().unwrap();
    assert!(matches!(&moved.kind, EntityKind::Line(l) if (l.a.y - 1.0).abs() < 1e-9), "{:?}", moved.kind);
}

#[test]
fn the_block_editor_on_the_drawing_itself_keeps_other_storeys_out_of_reach() {
    let (mut s, eg, _) = building();
    s.execute("bedit", &json!({ "name": "<Current Drawing>" })).unwrap();
    assert_eq!(view(&s, eg), StoreyView::Hidden);
    assert!(s.execute("move", &json!({ "handles": [eg.hex()], "from": [0, 0], "to": [5, 5] })).is_err());
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert_eq!(s.doc().unwrap().storeys.list.len(), 2);
}

#[test]
fn refedit_edits_a_block_drawn_on_another_storey() {
    let (mut s, r) = block_from_below();
    let v = s.execute("refedit", &json!({ "handle": r.hex() })).unwrap();
    let part = Handle::parse_hex(v["working"][0].as_str().unwrap()).unwrap();
    assert_eq!(view(&s, part), StoreyView::Current, "the working copy is on the current storey");
    s.execute("move", &json!({ "handles": [part.hex()], "from": [0, 0], "to": [0, 2] })).unwrap();
    s.execute("refclose", &json!({ "save": true })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none());
    let moved = d.block("Door").unwrap().entities.iter().next().unwrap();
    assert!(matches!(&moved.kind, EntityKind::Line(l) if (l.a.y - 2.0).abs() < 1e-9), "{:?}", moved.kind);
}

#[test]
fn a_setup_puts_objects_with_another_drawings_storey_on_the_start_storey() {
    let mut d = cadcraft_doc::Drawing::new_metric();
    let mut c = cadcraft_doc::Common::default();
    c.set_storey(Some(1));
    let l = cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(1.0, 0.0, 0.0) };
    let e = d.add(&Space::Model, c, EntityKind::Line(l)).unwrap();
    let t = cadcraft_doc::StoreyTemplate { names: vec!["Top".into(), "Start".into(), "Bottom".into()], start: "Start".into() };
    assert!(d.apply_storey_template(&t));
    assert_eq!(d.entity(e).and_then(|e| e.common.storey()), Some(d.storeys.home), "not on the storey that has the same id here");
}

// ---------------- commands that reach the whole drawing ----------------

fn name_of_current(s: &Session) -> String {
    s.doc().unwrap().storeys.current_storey().unwrap().name.clone()
}

fn text(s: &mut Session, at: [f64; 2], value: &str) -> Handle {
    h(&s.execute("text", &json!({ "at": at, "height": 1, "text": value })).unwrap())
}

fn order(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().map(|e| e.handle).collect()
}

#[test]
fn styles_follow_on_every_storey() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    let below = h(&s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, -3] })).unwrap());
    let style = {
        // A picture stored with the dimension, as a file brings it.
        let d = s.doc_mut().unwrap();
        d.modify_entity(below, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = Some("*D9".into());
            }
        })
        .unwrap();
        d.header.str("DIMSTYLE", "Standard")
    };
    s.execute("storey.up", &json!({})).unwrap();
    s.execute("dimstyle.dimension", &json!({ "name": style, "textHeight": 7.5 })).unwrap();
    let EntityKind::Dimension(dm) = dim(&s, below) else { panic!("a dimension") };
    assert_eq!(dm.block, None, "drawn again in the changed style");
    // The table commands act on every table of the drawing too, but not on one named elsewhere.
    s.execute("storey.down", &json!({})).unwrap();
    let table = h(&s.execute("table", &json!({ "at": [0, 50], "rows": 2, "cols": 2, "cells": [["1", "2"], ["3", "=A2+B2"]] })).unwrap());
    s.execute("storey.up", &json!({})).unwrap();
    s.execute("table.recalc", &json!({})).unwrap();
    let before = dump(&s);
    assert!(s.execute("table.recalc", &json!({ "handle": table.hex() })).is_err());
    assert_eq!(dump(&s), before);
}

#[test]
fn blockreplace_replaces_references_on_every_storey() {
    let mut s = Session::new();
    for name in ["A", "B"] {
        let c = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
        s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": [c.hex()], "keep": "delete" })).unwrap();
    }
    s.execute("storey.new", &json!({ "name": "EG" })).unwrap();
    s.execute("insert", &json!({ "name": "A", "at": [5, 5] })).unwrap();
    s.execute("storey.new", &json!({ "name": "OG1" })).unwrap();
    s.execute("insert", &json!({ "name": "A", "at": [5, 5] })).unwrap();
    s.execute("blockreplace", &json!({ "block": "A", "with": "B" })).unwrap();
    let blocks: Vec<String> =
        s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.clone()) } else { None }).collect();
    assert_eq!(blocks, ["B", "B"]);
}

#[test]
fn reordering_annotations_and_hatches_leaves_other_storeys() {
    let (mut s, _, _) = building();
    let own = text(&mut s, [0.0, 0.0], "own");
    let above = line(&mut s, [0.0, 6.0], [1.0, 6.0]);
    s.execute("storey.down", &json!({})).unwrap();
    let below = text(&mut s, [0.0, 0.0], "below");
    let last = line(&mut s, [0.0, 7.0], [1.0, 7.0]);
    s.execute("storey.up", &json!({})).unwrap();
    let r = s.execute("texttofront", &json!({})).unwrap();
    assert_eq!(r["moved"], 1, "the text of the current storey");
    let o = order(&s);
    let at = |h: Handle| o.iter().position(|x| *x == h).unwrap();
    assert!(at(own) > at(above) && at(below) < at(last));
}

#[test]
fn find_replaces_text_of_the_current_storey() {
    let (mut s, _, _) = building();
    let own = text(&mut s, [0.0, 0.0], "ROOM");
    s.execute("storey.down", &json!({})).unwrap();
    let below = text(&mut s, [0.0, 0.0], "ROOM");
    s.execute("storey.up", &json!({})).unwrap();
    let r = s.execute("find", &json!({ "find": "ROOM", "replace": "HALL" })).unwrap();
    let value = |h: Handle| if let EntityKind::Text(t) = dim(&s, h) { t.value } else { String::new() };
    assert_eq!((value(own).as_str(), value(below).as_str()), ("HALL", "ROOM"), "{r}");
}

#[test]
fn a_new_annotation_scale_leaves_other_storeys() {
    let (mut s, _, _) = building();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    let below = text(&mut s, [0.0, 0.0], "below");
    s.execute("storey.up", &json!({})).unwrap();
    let own = text(&mut s, [0.0, 0.0], "own");
    s.settings.annoautoscale = true;
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:2" })).unwrap();
    let has = |h: Handle| s.doc().unwrap().entity(h).unwrap().common.supports_scale("1:2");
    assert!(has(own) && !has(below));
}

#[test]
fn storeycopy_with_inferred_constraints_ties_no_storeys_together() {
    let (mut s, _, og) = building();
    s.execute("constraintinfer", &json!({ "value": 1 })).unwrap();
    s.execute("storeycopy", &json!({ "handles": [og.hex()], "to": "EG" })).unwrap();
    let d = s.doc().unwrap();
    let storeys = |c: &cadcraft_doc::Constraint| c.refs.iter().map(|r| storey_of(&s, r.handle)).collect::<std::collections::HashSet<_>>().len();
    assert!(d.constraints.iter().all(|c| storeys(c) == 1), "{:?}", d.constraints);
    s.execute("move", &json!({ "handles": [og.hex()], "delta": [0, 2] })).unwrap();
}

#[test]
fn an_objects_storey_is_not_raw_data_to_set() {
    let (mut s, _, og) = building();
    let before = dump(&s);
    let eg = id_of(&s, "EG");
    for app in ["CADCRAFT_STOREY", "cadcraft_storey"] {
        let r = s.execute("properties.set", &json!({ "handles": [og.hex()], "xdata": { app: [[1071, eg]] } }));
        assert!(r.unwrap_err().to_string().contains("STOREYMOVE"));
    }
    assert_eq!(dump(&s), before);
}

#[test]
fn zoom_extents_takes_in_the_blueprint_but_no_hidden_storey() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    line(&mut s, [0.0, 0.0], [5000.0, 0.0]);
    s.execute("storey.up", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(d.view_extents(&Space::Model).width() < 11.0);
    assert!(d.file_extents(&Space::Model).width() > 4999.0, "a file tells of every storey");
    s.execute("zoom.extents", &json!({})).unwrap();
    assert!(s.state().unwrap().view().height < 100.0);
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.execute("zoom.extents", &json!({})).unwrap();
    assert!(s.state().unwrap().view().height > 1000.0);
    assert!(s.doc().unwrap().extents(&Space::Model).width() < 11.0, "a plot leaves the blueprint out");
}

// ---------------- views and commands under way ----------------

fn draw_line_so_far(s: &mut Session) {
    s.cmdline("line").unwrap();
    s.cmdline("0,20").unwrap();
    s.cmdline("5,20").unwrap();
    assert!(s.running.is_some());
}

#[test]
fn what_a_command_drew_stays_on_the_storey_it_was_drawn_on() {
    for (id, p) in [("storey.current", json!({ "name": "EG" })), ("storey.new", json!({ "name": "OG2" })), ("storeycopy", json!({ "to": "EG" }))] {
        let (mut s, _, og) = building();
        let og1 = id_of(&s, "OG1");
        draw_line_so_far(&mut s);
        let drawn = s.doc().unwrap().model.last().unwrap().handle;
        let mut p = p;
        if id == "storeycopy" {
            p["handles"] = json!([og.hex()]);
        }
        s.execute(id, &p).unwrap();
        assert!(s.running.is_none(), "{id} ends the command");
        assert_eq!(storey_of(&s, drawn), Some(og1), "{id}");
        if id == "storeycopy" {
            assert_eq!(storey_of(&s, s.doc().unwrap().model.last().unwrap().handle), Some(id_of(&s, "EG")));
        }
        assert_eq!(s.state().unwrap().undo.last().map(|u| u.label.clone()).unwrap_or_default().contains("Line"), id == "storey.current");
    }
}

#[test]
fn what_was_picked_for_a_command_under_way_is_what_moves() {
    // As the palette and the dialog call them: without handles, on the selection they show.
    for (id, typed) in [("storeymove", "copy"), ("storeycopy", "copy"), ("storeymove", "fillet")] {
        let (mut s, _, og) = building();
        let other = line(&mut s, [0.0, 8.0], [10.0, 8.0]);
        // FILLET drops what was selected before it; COPY would take it at once.
        s.set_selection(if typed == "fillet" { vec![og] } else { Vec::new() });
        s.cmdline(typed).unwrap();
        if typed == "fillet" {
            s.cmdline("5,8").unwrap();
        } else {
            s.input(crate::Input::Pick(vec![other])).unwrap();
        }
        assert_eq!(s.selection(), [other], "{typed}");
        assert!(s.running.is_some(), "{typed}");
        let objects = s.doc().unwrap().model.len();
        s.execute(id, &json!({ "to": "EG" })).unwrap();
        assert!(s.running.is_none(), "{id} ends {typed}");
        let (eg, og1) = (id_of(&s, "EG"), id_of(&s, "OG1"));
        assert_eq!(storey_of(&s, og), Some(og1), "{id} during {typed}");
        if id == "storeymove" {
            assert_eq!(storey_of(&s, other), Some(eg), "{id} during {typed}");
        } else {
            assert_eq!(s.doc().unwrap().model.len(), objects + 1);
            assert_eq!(storey_of(&s, s.doc().unwrap().model.last().unwrap().handle), Some(eg));
        }
    }
}

#[test]
fn a_blueprint_switched_during_a_cancelled_command_is_no_step() {
    let (mut s, _, _) = building();
    s.undo().unwrap();
    s.state_mut().unwrap().saved = s.state().unwrap().doc.clone();
    let (undo, redo) = (s.state().unwrap().undo.len(), s.state().unwrap().redo.len());
    assert!(redo > 0);
    s.cmdline("line").unwrap();
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    assert!(s.running.is_some(), "the command goes on");
    s.cancel();
    let st = s.state().unwrap();
    assert_eq!((st.undo.len(), st.redo.len(), st.is_dirty()), (undo, redo, false));
    assert!(st.doc.ghost_storey.is_some());
}

#[test]
fn undo_back_to_the_saved_drawing_is_clean_on_any_storey() {
    let (mut s, _, _) = building();
    s.state_mut().unwrap().saved = s.state().unwrap().doc.clone();
    line(&mut s, [0.0, 9.0], [1.0, 9.0]);
    s.execute("storey.down", &json!({})).unwrap();
    s.undo().unwrap();
    assert_eq!(name_of_current(&s), "EG", "still looking at EG");
    assert!(!s.state().unwrap().is_dirty());
    // Without storeys, where only the blueprint colour of the theme differs.
    let mut s = Session::new();
    s.state_mut().unwrap().saved = s.state().unwrap().doc.clone();
    line(&mut s, [0.0, 9.0], [1.0, 9.0]);
    s.view_change(|d| d.ghost_color = cadcraft_color::Rgb(1, 2, 3)).unwrap();
    s.undo().unwrap();
    assert!(!s.state().unwrap().is_dirty());
}

#[test]
fn undo_keeps_the_last_blueprint_in_mind() {
    let (mut s, _, _) = building();
    s.execute("storey.new", &json!({ "name": "OG2" })).unwrap();
    line(&mut s, [0.0, 9.0], [1.0, 9.0]);
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    s.undo().unwrap();
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, Some(id_of(&s, "EG")), "not the one next to OG2");
}

#[test]
fn a_late_save_confirmation_takes_a_view_change_for_none() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    s.state_mut().unwrap().save_started();
    let written = s.state().unwrap().drawing().clone();
    s.execute("storey.up", &json!({})).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.state_mut().unwrap().save_confirmed(&written);
    assert!(!s.state().unwrap().is_dirty());
    s.state_mut().unwrap().save_started();
    let written = s.state().unwrap().drawing().clone();
    line(&mut s, [0.0, 9.0], [1.0, 9.0]);
    s.execute("storey.up", &json!({})).unwrap();
    s.state_mut().unwrap().save_confirmed(&written);
    assert!(s.state().unwrap().is_dirty(), "the line is not in the file");
}

#[test]
fn a_storey_replaces_every_group_a_file_left() {
    let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
    let mut common = cadcraft_doc::Common {
        xdata: vec![tag(1001, "CADCRAFT_STOREY"), tag(1001, "ACME"), tag(1070, "1"), tag(1001, "cadcraft_storey"), tag(1071, "7")],
        ..Default::default()
    };
    common.set_storey(Some(3));
    let kept: Vec<_> = common.xdata.iter().map(|t| (t.code, t.value.as_str())).collect();
    assert_eq!(kept, [(1001, "ACME"), (1070, "1"), (1001, "CADCRAFT_STOREY"), (1071, "3")]);
}

#[test]
fn a_storey_named_like_a_keyword_is_reached_by_its_name() {
    let mut s = Session::new();
    for name in ["G", "D", "O"] {
        s.execute("storey.new", &json!({ "name": name })).unwrap();
    }
    let current = |s: &Session| s.doc().unwrap().storeys.current_storey().map(|x| x.name.clone()).unwrap_or_default();
    s.cmdline("storey").unwrap();
    s.cmdline("d").unwrap();
    assert_eq!(current(&s), "D", "the storey, not Delete");
    s.cmdline("G").unwrap();
    assert_eq!(current(&s), "G");
    // The underscore still asks for the option; at its prompt O is the storey, not Off.
    s.cmdline("_g").unwrap();
    s.cmdline("o").unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, Some(id_of(&s, "O")));
    s.cmdline("ghost").unwrap();
    s.cmdline("off").unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, None);
    assert_eq!(s.doc().unwrap().storeys.list.len(), 3);
}

#[test]
fn a_setup_with_an_unknown_start_is_refused_and_without_one_starts_on_top() {
    let mut s = Session::new();
    line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    let e = s.execute("storey.template", &json!({ "names": ["OG", "EG", "UG"], "start": "E.G." })).unwrap_err().to_string();
    assert!(e.contains("E.G."), "{e}");
    assert!(!s.doc().unwrap().storeys.active());
    s.execute("storey.template", &json!({ "names": ["OG", "EG", "UG"] })).unwrap();
    assert_eq!(s.doc().unwrap().storeys.current, id_of(&s, "OG"));
}

#[test]
fn storeymove_leaves_objects_on_locked_layers() {
    let (mut s, _, og) = building();
    s.execute("layer.new", &json!({ "name": "Axes", "current": true })).unwrap();
    let axis = line(&mut s, [0.0, 7.0], [10.0, 7.0]);
    s.execute("layer.set", &json!({ "name": "Axes", "locked": true })).unwrap();
    let r = s.execute("storeymove", &json!({ "handles": [og.hex(), axis.hex()], "to": "EG" })).unwrap();
    assert_eq!((r["moved"].as_u64(), r["locked"].as_u64()), (Some(1), Some(1)), "{r}");
    assert_eq!(storey_of(&s, og), Some(id_of(&s, "EG")));
    assert_eq!(storey_of(&s, axis), Some(id_of(&s, "OG1")));
    assert!(s.execute("storeymove", &json!({ "handles": [axis.hex()], "to": "EG" })).is_err());
}

#[test]
fn storeycopy_copies_groups_as_groups() {
    let (mut s, _, og) = building();
    let other = line(&mut s, [0.0, 7.0], [10.0, 7.0]);
    s.execute("group", &json!({ "name": "Stair", "handles": [og.hex(), other.hex()] })).unwrap();
    let r = s.execute("storeycopy", &json!({ "handles": [og.hex(), other.hex()], "to": "EG" })).unwrap();
    let copies: Vec<Handle> = r["handles"].as_array().unwrap().iter().map(|v| Handle::parse_hex(v.as_str().unwrap()).unwrap()).collect();
    let d = s.doc().unwrap();
    assert_eq!(d.groups.len(), 2);
    assert!(d.groups.iter().any(|g| g.members == copies), "{:?}", d.groups);
}

#[test]
fn arc_continue_starts_from_the_current_storey() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    let (end, _) = super::super::curves::last_curve_end(&s).unwrap();
    assert!(end.near(Vec2::new(10.0, 0.0), 1e-9), "the wall on EG, not the later line on OG1: {end:?}");
}

#[test]
fn a_new_storey_leaves_the_blueprint_of_the_old_one_remembered() {
    let (mut s, _, _) = building();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.new", &json!({ "name": "OG2" })).unwrap();
    s.execute("storey.ghost", &json!({ "name": "OG1" })).unwrap();
    s.execute("storey.current", &json!({ "name": "OG1" })).unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, Some(id_of(&s, "EG")));
}

#[test]
fn nothing_goes_to_another_storey_while_a_reference_is_edited() {
    let (mut s, _, og) = building();
    s.execute("block", &json!({ "name": "Door", "base": [0, 0], "handles": [og.hex()], "keep": "delete" })).unwrap();
    let ins = h(&s.execute("insert", &json!({ "name": "Door", "at": [5, 5] })).unwrap());
    s.execute("refedit", &json!({ "handle": ins.hex() })).unwrap();
    let work = s.selection();
    let before = dump(&s);
    let e = s.execute("storeycopy", &json!({ "handles": [work[0].hex()], "to": "EG" })).unwrap_err().to_string();
    assert!(e.contains("REFCLOSE"), "{e}");
    let e = s.execute("storey.import", &json!({ "file": "/no/such/plan.dxf" })).unwrap_err().to_string();
    assert!(e.contains("REFCLOSE"), "{e}");
    assert_eq!(dump(&s), before);
}

#[test]
fn undo_keeps_a_blueprint_colour_chosen_for_the_drawing() {
    let (mut s, _, _) = building();
    s.execute("storey.ghost", &json!({ "name": "EG", "color": "#ff0000" })).unwrap();
    s.undo().unwrap();
    let d = s.doc().unwrap();
    assert_eq!((d.ghost_color, d.ghost_color_chosen), (cadcraft_color::Rgb(255, 0, 0), true));
    s.execute("storey.ghost", &json!({ "color": null })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!((d.ghost_color, d.ghost_color_chosen), (cadcraft_doc::DEFAULT_GHOST_COLOR, false));
}

#[test]
fn an_object_back_from_a_layout_lands_on_the_current_storey() {
    let (mut s, eg, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("chspace", &json!({ "handles": [eg.hex()] })).unwrap();
    assert_eq!(storey_of(&s, eg), None, "paper space has no storeys");
    s.execute("storey.up", &json!({})).unwrap();
    s.state_mut().unwrap().space = Space::Paper("Layout1".into());
    s.execute("chspace", &json!({ "handles": [eg.hex()] })).unwrap();
    assert_eq!(s.doc().unwrap().space_of(eg), Some(Space::Model));
    assert_eq!(storey_of(&s, eg), Some(id_of(&s, "OG1")));
}

#[test]
fn a_constraint_off_on_another_storey_waits_until_that_storey_is_current() {
    let (mut s, eg, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("geomconstraint", &json!({ "type": "horizontal", "h1": eg.hex() })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    // As another program leaves it: the line turned, the constraint kept.
    s.doc_mut().unwrap().modify_entity(eg, |e| e.kind.transform(&cadcraft_geom::Mat3::rotate(0.3))).unwrap();
    let turned = dim(&s, eg);
    let new = line(&mut s, [0.0, 20.0], [5.0, 20.0]);
    assert!(s.doc().unwrap().entity(new).is_some(), "drawing on OG1 goes on");
    for typed in ["line", "0,30", "5,30", ""] {
        s.cmdline(typed).unwrap();
    }
    assert_eq!(dim(&s, eg), turned, "and EG is as it was");
    s.execute("storey.down", &json!({})).unwrap();
    line(&mut s, [0.0, 40.0], [5.0, 40.0]);
    let EntityKind::Line(l) = dim(&s, eg) else { panic!("a line") };
    assert!((l.a.y - l.b.y).abs() < 1e-6, "on EG it holds again: {l:?}");
}

#[test]
fn a_parameter_moves_on_other_storeys_only_what_it_drives() {
    let (mut s, eg, og) = building();
    s.execute("parameters", &json!({ "name": "width", "value": 10 })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    let driven = line(&mut s, [0.0, 50.0], [10.0, 50.0]);
    s.execute("dclinear", &json!({ "h1": driven.hex(), "expr": "width" })).unwrap();
    s.execute("geomconstraint", &json!({ "type": "horizontal", "h1": eg.hex() })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    s.execute("geomconstraint", &json!({ "type": "horizontal", "h1": og.hex() })).unwrap();
    // As another program leaves it: the line turned, the constraint kept.
    s.doc_mut().unwrap().modify_entity(eg, |e| e.kind.transform(&cadcraft_geom::Mat3::rotate(0.3))).unwrap();
    let turned = dim(&s, eg);
    s.execute("parameters", &json!({ "name": "depth", "value": 3 })).unwrap();
    assert_eq!(dim(&s, eg), turned, "a new parameter");
    s.execute("parameters", &json!({ "name": "width", "value": 12 })).unwrap();
    assert_eq!(dim(&s, eg), turned, "one that drives another line");
    let EntityKind::Line(l) = dim(&s, driven) else { panic!("a line") };
    assert!((l.a.xy().dist(l.b.xy()) - 12.0).abs() < 1e-6, "{l:?}");
}

#[test]
fn a_parameter_reaches_the_constraints_of_every_storey() {
    let (mut s, eg, og) = building();
    s.execute("parameters", &json!({ "name": "width", "value": 10 })).unwrap();
    s.execute("dclinear", &json!({ "h1": og.hex(), "expr": "width" })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("dclinear", &json!({ "h1": eg.hex(), "expr": "width" })).unwrap();
    s.execute("parameters", &json!({ "name": "width", "value": 12 })).unwrap();
    for h in [eg, og] {
        let EntityKind::Line(l) = dim(&s, h) else { panic!("a line") };
        assert!((l.a.xy().dist(l.b.xy()) - 12.0).abs() < 1e-6, "{l:?}");
    }
}

#[test]
fn a_setup_with_names_that_are_none_is_refused() {
    let mut s = Session::new();
    for names in [json!("EG"), json!(["OG", 1, "EG"]), json!(["OG\nx", "EG"]), json!(["OG", " "])] {
        assert!(s.execute("storey.template", &json!({ "names": names })).is_err(), "{names}");
        assert!(!s.doc().unwrap().storeys.active());
    }
    s.execute("storey.template", &json!({ "names": null })).unwrap();
    assert!(s.doc().unwrap().storeys.active(), "none given: the default");
}

/// `building`, on OG1 with a copy of EG's wall right above it.
fn stacked() -> (Session, Handle, Handle) {
    let (mut s, eg, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    let copy = h(&s.execute("storeycopy", &json!({ "handles": [eg.hex()], "to": "OG1" })).unwrap());
    s.execute("storey.up", &json!({})).unwrap();
    (s, eg, copy)
}

#[test]
fn a_dimension_follows_the_copy_above_its_original() {
    let (mut s, _, copy) = stacked();
    let assoc = |s: &Session, h: Handle| {
        let EntityKind::Dimension(dm) = dim(s, h) else { panic!("a dimension") };
        dm.assoc.iter().map(|a| a.handle).collect::<Vec<_>>()
    };
    let d = h(&s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap());
    assert_eq!(assoc(&s, d), [copy, copy]);
    s.execute("dimdisassociate", &json!({ "handles": [d.hex()] })).unwrap();
    s.execute("dimreassociate", &json!({ "handles": [d.hex()] })).unwrap();
    assert_eq!(assoc(&s, d), [copy, copy]);
    let index = crate::assoc::SnapIndex::new(s.doc().unwrap(), &Space::Model);
    assert_eq!(index.find(Vec2::ZERO).map(|f| f.0), Some(copy), "chains of dimensions too");
}

#[test]
fn isolate_leaves_the_other_storeys_shown() {
    let (mut s, eg, og) = building();
    let other = line(&mut s, [0.0, 7.0], [10.0, 7.0]);
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    let r = s.execute("isolateobjects", &json!({ "handles": [og.hex()] })).unwrap();
    assert_eq!(r["hidden"], 1);
    let d = s.doc().unwrap();
    assert!(d.hidden_objects.contains(&other) && !d.hidden_objects.contains(&eg));
    assert!(d.is_ghost(d.entity(eg).unwrap()), "the blueprint stays");
}

#[test]
fn dimbreak_breaks_at_what_crosses_on_the_storey() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    line(&mut s, [2.0, 5.0], [2.0, 20.0]);
    s.execute("storey.up", &json!({})).unwrap();
    let d = h(&s.execute("dimlinear", &json!({ "p1": [0, 5], "p2": [10, 5], "at": [5, 12] })).unwrap());
    let breaks = |s: &Session| {
        let EntityKind::Dimension(dm) = dim(s, d) else { panic!("a dimension") };
        dm.marks.breaks.iter().map(|b| b.at.x).collect::<Vec<_>>()
    };
    s.execute("dimbreak", &json!({ "handles": [d.hex()] })).unwrap();
    assert!(!breaks(&s).iter().any(|x| (x - 2.0).abs() < 1e-6), "{:?}", breaks(&s));
    line(&mut s, [8.0, 6.0], [8.0, 20.0]);
    s.execute("dimbreak", &json!({ "handles": [d.hex()] })).unwrap();
    assert!(breaks(&s).iter().any(|x| (x - 8.0).abs() < 1e-6), "{:?}", breaks(&s));
}

#[test]
fn tabledit_at_a_point_takes_the_table_that_shows() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    let below = h(&s.execute("table", &json!({ "at": [0, 0], "title": "Parts", "cols": 2, "rows": 1, "rowHeight": 1.0, "colWidth": 3.0 })).unwrap());
    let copy = h(&s.execute("storeycopy", &json!({ "handles": [below.hex()], "to": "OG1" })).unwrap());
    s.execute("storey.up", &json!({})).unwrap();
    let before = (dim(&s, below), dim(&s, copy));
    s.execute("tabledit", &json!({ "at": [1.5, -0.5], "text": "Doors" })).unwrap();
    assert_eq!(dim(&s, below), before.0);
    assert_ne!(dim(&s, copy), before.1);
}

#[test]
fn compare_shows_the_current_storey_and_what_changed_storeys() {
    let (mut s, eg, og) = building();
    let now = s.doc().unwrap().clone();
    s.open_drawing(now, "Now", None);
    s.execute("storey.current", &json!({ "name": "OG1" })).unwrap();
    // On EG something new and the wall moved: nothing of that is on OG1.
    s.execute("storey.down", &json!({})).unwrap();
    line(&mut s, [50.0, 0.0], [60.0, 0.0]);
    s.execute("move", &json!({ "handles": [eg.hex()], "delta": [0, 1] })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    let counts = |r: &Value| ["added", "removed", "changed"].map(|k| r["counts"][k].as_u64().unwrap());
    assert_eq!(counts(&r), [0, 0, 0], "{r}");
    // A wall that went to another storey is a change, seen from either.
    s.execute("storeymove", &json!({ "handles": [og.hex()], "to": "EG" })).unwrap();
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    assert_eq!(counts(&r), [0, 0, 1], "{r}");
    s.execute("storey.down", &json!({})).unwrap();
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    assert_eq!(counts(&r), [1, 0, 2], "{r}");
}

#[test]
fn esc_brings_back_no_selection_of_a_storey_left_meanwhile() {
    let (mut s, _, og) = building();
    s.set_selection(vec![og]);
    s.cmdline("zoom").unwrap();
    let id = id_of(&s, "EG");
    s.view_change(|d| d.storeys.current = id).unwrap();
    s.cancel();
    assert!(s.selection().is_empty(), "{:?}", s.selection());
}

#[test]
fn text_goes_on_below_the_last_text_of_the_storey() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("text", &json!({ "at": [0, 0], "text": "EG", "height": 1 })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    s.execute("text", &json!({ "at": [100, 0], "text": "OG", "height": 1 })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    for typed in ["text", "", "Next", ""] {
        s.cmdline(typed).unwrap();
    }
    let d = s.doc().unwrap();
    let next = d.model.iter().find_map(|e| if let EntityKind::Text(t) = &e.kind { (t.value == "Next").then_some(t) } else { None }).unwrap();
    assert!(next.insert.x.abs() < 1e-9, "below the text on EG: {:?}", next.insert);
}

#[test]
fn looking_at_another_storey_in_the_block_editor_is_no_edit() {
    let (mut s, _, _) = building();
    s.execute("bedit", &json!({ "name": "<Current Drawing>" })).unwrap();
    assert!(!s.state().unwrap().block_unsaved());
    s.execute("storey.down", &json!({})).unwrap();
    assert!(!s.state().unwrap().block_unsaved());
    line(&mut s, [0.0, 1.0], [1.0, 1.0]);
    s.execute("storey.up", &json!({})).unwrap();
    assert!(s.state().unwrap().block_unsaved(), "an edit stays one");
}

#[test]
fn commands_on_the_whole_space_take_the_current_storey() {
    let (mut s, eg, copy) = stacked();
    let twice = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("overkill", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(eg).is_some(), "EG's wall is no duplicate");
    assert_eq!([copy, twice].iter().filter(|h| d.entity(**h).is_some()).count(), 1);
    let r = s.execute("qselect", &json!({ "type": "Line" })).unwrap();
    assert_eq!(s.selection().len(), 2, "{r}");
    let r = s.execute("loops", &json!({})).unwrap();
    assert!(!r.to_string().contains(&format!("\"{}\"", eg.hex())), "{r}");
}

#[test]
fn hatchedit_ties_a_hatch_to_the_outline_on_its_storey() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    let below = h(&s.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 10] })).unwrap());
    let copy = h(&s.execute("storeycopy", &json!({ "handles": [below.hex()], "to": "OG1" })).unwrap());
    s.execute("storey.up", &json!({})).unwrap();
    let hatch = h(&s.execute("hatch", &json!({ "handles": [copy.hex()], "pattern": "SOLID", "associative": false })).unwrap());
    s.execute("hatchedit", &json!({ "handles": [hatch.hex()], "associative": true })).unwrap();
    let EntityKind::Hatch(x) = dim(&s, hatch) else { panic!("a hatch") };
    assert!(x.associative);
    assert_eq!(x.loops[0].sources, [copy]);
}

#[test]
fn undo_and_redo_of_an_import_bring_the_blueprint_along() {
    let (mut s, _, _) = building();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    // As STOREY.IMPORT leaves it: a new storey, shown beneath.
    let before = s.state().unwrap().doc.clone();
    s.execute("storey.new", &json!({ "name": "Plan", "current": false })).unwrap();
    let plan = id_of(&s, "Plan");
    std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc).ghost_storey = Some(plan);
    assert!(!before.storeys.contains(plan));
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, Some(id_of(&s, "EG")), "the blueprint shown before");
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, Some(plan), "the plan shows again");
    // Switched off by hand, it stays off.
    s.execute("storey.ghost", &json!({ "name": null })).unwrap();
    line(&mut s, [0.0, 7.0], [1.0, 7.0]);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().ghost_storey, None);
}

#[test]
fn undo_inside_a_command_keeps_the_blueprint_switched_on_meanwhile() {
    let (mut s, _, _) = building();
    s.cmdline("offset").unwrap();
    s.cmdline("1").unwrap();
    s.cmdline("5,5").unwrap();
    s.cmdline("5,9").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 3, "one offset made");
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    let ghost = s.doc().unwrap().ghost_storey;
    assert!(ghost.is_some() && s.running.is_some());
    s.cmdline("u").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 2, "the offset is taken back");
    assert_eq!(s.doc().unwrap().ghost_storey, ghost, "the blueprint is not");
}

#[test]
fn an_array_closes_without_what_was_drawn_on_another_storey_meanwhile() {
    for save in [true, false] {
        let (mut s, _, og) = building();
        let r = s
            .execute("arrayrect", &json!({ "handles": [og.hex()], "rows": 2, "cols": 2, "rowSpacing": 20, "colSpacing": 20, "associative": true }))
            .unwrap();
        let array = h(&r);
        s.execute("arrayedit", &json!({ "handle": array.hex(), "source": {} })).unwrap();
        s.execute("storey.down", &json!({})).unwrap();
        let below = line(&mut s, [50.0, 0.0], [60.0, 0.0]);
        s.execute("storey.up", &json!({})).unwrap();
        s.execute("arrayclose", &json!({ "save": save })).unwrap_or_else(|e| panic!("save {save}: {e}"));
        assert_eq!(storey_of(&s, below), Some(id_of(&s, "EG")), "save {save}: the line on EG stays");
        assert!(s.execute("arrayclose", &json!({ "save": save })).is_err(), "save {save}: no array is open any more");
    }
}

#[test]
fn a_storey_command_that_changes_nothing_is_no_step() {
    let (mut s, _, og) = building();
    s.execute("storey.home", &json!({ "name": "OG1" })).unwrap();
    line(&mut s, [0.0, 7.0], [1.0, 7.0]);
    s.undo().unwrap();
    let before = s.state().unwrap().doc.clone();
    for (id, p) in [
        ("storey.rename", json!({ "name": "OG1", "newName": "OG1" })),
        ("storey.home", json!({ "name": "OG1" })),
        ("storey.order", json!({ "name": "OG1", "index": 9 })),
    ] {
        s.execute(id, &p).unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc), "{id}");
    }
    assert!(s.execute("storeymove", &json!({ "handles": [og.hex()], "to": "OG1" })).is_err(), "it is there already");
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 3, "Redo is still there");
}

#[test]
fn a_dimension_chain_goes_on_from_the_current_storey_only() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [5, 0], "at": [2, -1] })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    assert!(s.execute("dimcontinue", &json!({ "points": [[8, 3]] })).is_err(), "the dimension on EG is out of reach");
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("dimcontinue", &json!({ "points": [[8, 0]] })).unwrap();
}

#[test]
fn a_new_storey_with_an_unusable_index_is_refused() {
    let (mut s, _, _) = building();
    for index in [json!("0"), json!(-1), json!(1.5)] {
        assert!(s.execute("storey.new", &json!({ "name": "X", "index": index })).is_err(), "{index}");
    }
    s.execute("storey.new", &json!({ "name": "UG", "index": 0 })).unwrap();
    assert_eq!(s.doc().unwrap().storeys.list[0].name, "UG");
}

/// A proxy with a picture (a line at `y`) on the current storey.
fn proxy(s: &mut Session, y: f64) -> Handle {
    let at = |x| cadcraft_geom::Vec3::new(x, y, 0.0);
    let drawn = cadcraft_doc::Entity::new(Handle(0), EntityKind::Line(cadcraft_doc::Line { a: at(0.0), b: at(10.0) }));
    let unknown = cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: vec![drawn] };
    let d = std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc);
    let mut c = cadcraft_doc::Common::default();
    c.set_storey(Some(d.storeys.current));
    d.add(&Space::Model, c, EntityKind::Unknown(unknown)).unwrap()
}

#[test]
fn exploding_all_proxies_takes_those_of_the_current_storey() {
    let (mut s, _, _) = building();
    let above = proxy(&mut s, 1.0);
    s.execute("storey.down", &json!({})).unwrap();
    let below = proxy(&mut s, 2.0);
    let r = s.execute("explode", &json!({ "proxies": true })).unwrap();
    assert_eq!(r["exploded"], 1, "{r}");
    let d = s.doc().unwrap();
    assert!(d.entity(above).is_some() && d.entity(below).is_none());
}

#[test]
fn a_comparison_exports_onto_the_storey_compared() {
    let mut s = Session::new();
    // Several, so the last one's handle is none of the other drawing's.
    for x in 0..9 {
        line(&mut s, [70.0 + f64::from(x), 0.0], [70.0 + f64::from(x), 9.0]);
    }
    let old = s.doc().unwrap().clone();
    let (mut s, _, _) = building();
    s.execute("storey.home", &json!({ "name": "EG" })).unwrap();
    let mine = s.active;
    let other = s.open_drawing(old, "Old", None);
    s.active = mine;
    s.execute("compare", &json!({ "document": other })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let d = s.doc().unwrap();
    let theirs = d.model.iter().find(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.x == 78.0)).expect("the other drawing's line");
    assert!(d.on_current_storey(theirs), "{r}");
    assert_eq!(d.storeys.current_storey().unwrap().name, "OG1");
    // Not compared, so not shown as the same in both.
    assert!(d.model.iter().all(|e| d.on_current_storey(e)), "{r}");
}

#[test]
fn storeymove_keeps_a_dimension_another_expression_uses() {
    let (mut s, _, a) = building();
    let b = line(&mut s, [0.0, 8.0], [10.0, 8.0]);
    let c = line(&mut s, [0.0, 12.0], [4.0, 12.0]);
    s.execute("dimconstraint", &json!({ "type": "vertical", "h1": a.hex(), "h2": b.hex() })).unwrap();
    s.execute("dimconstraint", &json!({ "type": "aligned", "h1": c.hex(), "expr": "d1/2" })).unwrap();
    let before = s.state().unwrap().doc.clone();
    let e = s.execute("storeymove", &json!({ "handles": [b.hex()], "to": "EG" })).unwrap_err().to_string();
    assert!(e.contains("`d1` is used by `d2`"), "{e}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc), "nothing changed");
    // With the one that uses it gone, the move goes ahead.
    s.execute("delconstraint", &json!({ "handles": [c.hex()] })).unwrap();
    s.execute("storeymove", &json!({ "handles": [b.hex()], "to": "EG" })).unwrap();
}

#[test]
fn a_storey_visited_by_a_lisp_routine_is_no_step() {
    let (mut s, _, _) = building();
    line(&mut s, [0.0, 7.0], [1.0, 7.0]);
    s.undo().unwrap();
    let steps = s.state().unwrap().undo.len();
    let r = s.execute("lisp", &json!({ "code": "(command \"STOREY\" \"EG\" \"\")" })).unwrap();
    assert!(r["error"].is_null(), "{r}");
    assert_eq!(s.doc().unwrap().storeys.current, id_of(&s, "EG"));
    assert_eq!(s.state().unwrap().undo.len(), steps, "no step");
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 3, "Redo is still there");
}

#[test]
fn the_storey_stays_while_a_lisp_routine_runs() {
    let (mut s, _, _) = building();
    s.lisp_eval("(setq i 0) (repeat 1000000 (setq i (1+ i)))", false, false, Vec::new()).unwrap();
    assert!(s.lisp_busy());
    assert!(s.execute("storey.down", &json!({})).is_err());
    assert_eq!(s.doc().unwrap().storeys.current, id_of(&s, "OG1"));
    s.cancel();
    s.execute("storey.down", &json!({})).unwrap();
}

#[test]
fn an_object_deleted_before_there_were_storeys_comes_back_on_the_current_one() {
    let mut s = Session::new();
    let gone = line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    let code = format!("(setq e (handent \"{}\")) (entdel e) (command \"STOREY\" \"New\" \"EG\" \"New\" \"OG\" \"\") (entdel e)", gone.hex());
    // As typed at the command line: no command's passes come after it.
    s.lisp_eval(&code, false, false, Vec::new()).unwrap();
    assert_eq!(storey_of(&s, gone), Some(id_of(&s, "OG")));
}

#[test]
fn shapes_and_sheet_frames_are_those_of_the_current_storey() {
    let (mut s, _, _) = building();
    let sheet = h(&s.execute("rectang", &json!({ "p1": [0, 100], "p2": [420, 397] })).unwrap());
    s.execute("storeycopy", &json!({ "handles": [sheet.hex()], "to": "EG" })).unwrap();
    let r = s.execute("shapes", &json!({})).unwrap();
    assert_eq!(r["count"], 1, "the frame on OG1: {r}");
}

#[test]
fn a_filled_text_on_the_blueprint_is_drawn_without_its_fill() {
    let (mut s, _, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    let note = h(&s.execute("mtext", &json!({ "at": [0, 20], "text": "ROOM", "height": 1 })).unwrap());
    s.execute("storey.up", &json!({})).unwrap();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    let drawn = |s: &Session| {
        let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
        list.prims.iter().filter(|p| p.handle == note).count()
    };
    let plain = drawn(&s);
    let d = std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc);
    d.model.modify(note, |e| {
        if let EntityKind::MText(t) = &mut e.kind {
            t.background = Some(cadcraft_doc::MTextBackground { mask: 1, scale: 1.5, color: Some(cadcraft_color::Color::Index(1)) });
        }
    });
    assert!(plain > 0);
    assert_eq!(drawn(&s), plain, "in one colour the fill would hide the text");
    s.execute("storey.down", &json!({})).unwrap();
    assert_eq!(drawn(&s), plain + 1, "on its own storey it has its fill");
}

#[test]
fn a_setup_that_fails_changes_nothing() {
    let mut s = Session::new();
    line(&mut s, [0.0, 0.0], [1.0, 0.0]);
    line(&mut s, [0.0, 1.0], [1.0, 1.0]);
    s.undo().unwrap();
    let steps = s.state().unwrap().undo.len();
    assert!(s.execute("storey.template", &json!({ "names": [] })).is_err());
    assert_eq!(s.state().unwrap().undo.len(), steps, "no step");
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 2, "Redo is still there");
}

/// A door block on EG and OG1 (current), its reference on EG first in the drawing.
fn doors() -> (Session, Handle, Handle) {
    let (mut s, eg, _) = building();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("block", &json!({ "name": "DOOR", "handles": [eg.hex()], "base": [0, 0] })).unwrap();
    let below = h(&s.execute("insert", &json!({ "name": "DOOR", "at": [0, 0] })).unwrap());
    s.execute("storey.up", &json!({})).unwrap();
    let here = h(&s.execute("insert", &json!({ "name": "DOOR", "at": [0, 9] })).unwrap());
    (s, below, here)
}

#[test]
fn refedit_by_name_takes_the_reference_on_the_current_storey() {
    let (mut s, below, here) = doors();
    let r = s.execute("refedit", &json!({ "name": "DOOR" })).unwrap();
    assert_eq!(r["insert"], here.hex());
    assert!(!s.selection().is_empty(), "the working copies are selected");
    // An object of another storey can't join the working set: REFCLOSE would take it from there.
    let e = s.execute("refset", &json!({ "add": [below.hex()] })).unwrap_err().to_string();
    assert!(e.contains("another storey"), "{e}");
    s.execute("refclose", &json!({ "save": true })).unwrap();
    assert!(s.doc().unwrap().entity(below).is_some());
}

#[test]
fn block_references_are_extracted_from_the_current_storey() {
    let (mut s, _, _) = doors();
    let r = s.execute("dataextraction", &json!({ "blocks": "DOOR", "combine": false })).unwrap();
    assert_eq!(r["rows"].as_array().map(Vec::len), Some(1), "{r}");
}

#[test]
fn the_lists_of_objects_hold_what_commands_take() {
    let (mut s, _, og) = building();
    s.execute("mtext", &json!({ "at": [0, 20], "text": "HERE", "height": 1 })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.execute("mtext", &json!({ "at": [0, 20], "text": "BELOW", "height": 1 })).unwrap();
    s.execute("storey.up", &json!({})).unwrap();
    let r = s.execute("entities", &json!({ "type": "Line" })).unwrap();
    assert_eq!((&r["count"], &r["entities"][0]["handle"]), (&json!(1), &json!(og.hex())), "{r}");
    let r = s.execute("texts", &json!({})).unwrap();
    assert!(r["count"] == 1 && r.to_string().contains("HERE"), "{r}");
    let r = s.execute("drawing.inspect", &json!({})).unwrap();
    assert_eq!((&r["counts"]["Line"], r["entities"].as_array().map(Vec::len)), (&json!(1), Some(2)), "{r}");
}

#[test]
fn storeymove_says_what_no_longer_follows() {
    let (mut s, _, og) = building();
    let d = s.execute("dimlinear", &json!({ "p1": [0, 5], "p2": [10, 5], "at": [5, 8] })).unwrap();
    assert_eq!(assoc(&s, h(&d)).len(), 2, "associative");
    let r = s.execute("storeymove", &json!({ "handles": [og.hex()], "to": "EG" })).unwrap();
    assert!(r["message"].as_str().is_some_and(|m| m.contains("1 dimension(s)")), "{r}");
}

#[test]
fn constraints_refuse_objects_of_other_storeys() {
    let (mut s, eg, og) = building();
    for (id, p) in [
        ("geomconstraint", json!({ "type": "parallel", "h1": eg.hex(), "h2": og.hex() })),
        ("geomconstraint", json!({ "type": "coincident", "h1": og.hex(), "h2": eg.hex() })),
        ("dimconstraint", json!({ "type": "aligned", "h1": eg.hex() })),
    ] {
        let e = s.execute(id, &p).unwrap_err().to_string();
        assert!(e.contains("another storey"), "{id} {p}: {e}");
    }
    assert!(s.doc().unwrap().constraints.is_empty());
}

#[test]
fn the_storey_stays_while_a_lisp_routine_asks_for_input() {
    let (mut s, _, _) = building();
    s.lisp_eval("(setq p (getpoint \"Point: \"))", false, false, Vec::new()).unwrap();
    assert!(s.prompting() && !s.lisp_busy());
    for id in ["storey.down", "storeycopy"] {
        let e = s.execute(id, &json!({})).unwrap_err().to_string();
        assert!(e.contains("LISP"), "{id}: {e}");
    }
    assert_eq!(s.doc().unwrap().storeys.current, id_of(&s, "OG1"));
    s.cancel();
    s.execute("storey.down", &json!({})).unwrap();
}

#[test]
fn a_command_taken_back_after_a_blueprint_switch_is_no_step() {
    let (mut s, _, og) = building();
    line(&mut s, [0.0, 9.0], [1.0, 9.0]);
    s.undo().unwrap();
    let steps = |s: &Session| (s.state().unwrap().undo.len(), s.state().unwrap().redo.len());
    let before = steps(&s);
    assert_eq!(before.1, 1);
    let place = dump(&s);
    s.set_selection(vec![og]);
    for (i, input) in ["mocoro", "0,5", "move", "0,6", "undo", "exit"].into_iter().enumerate() {
        if i == 4 {
            assert_ne!(dump(&s), place, "moved");
            s.execute("storey.ghost.toggle", &json!({})).unwrap();
        }
        s.cmdline(input).unwrap();
    }
    assert!(s.running.is_none());
    assert_eq!(dump(&s), place);
    assert!(s.doc().unwrap().ghost_storey.is_some());
    assert_eq!(steps(&s), before, "nothing to undo, and Redo is still there");
}

#[test]
fn a_block_edit_leaves_what_was_drawn_on_another_storey_there() {
    let (mut s, _, _) = doors();
    s.execute("refedit", &json!({ "name": "DOOR" })).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    let below = line(&mut s, [50.0, 0.0], [60.0, 0.0]);
    s.execute("storey.up", &json!({})).unwrap();
    let here = line(&mut s, [0.0, 8.0], [1.0, 8.0]);
    s.execute("refclose", &json!({ "save": true })).unwrap();
    assert_eq!(storey_of(&s, below), Some(id_of(&s, "EG")));
    let d = s.doc().unwrap();
    assert!(d.model.get(here).is_none(), "drawn on the storey of the reference: part of the block");
    assert_eq!(d.block("DOOR").unwrap().entities.len(), 2);
}

#[test]
fn a_save_confirmed_after_a_view_change_and_an_edit_holds_once_the_edit_is_undone() {
    let (mut s, _, _) = building();
    s.state_mut().unwrap().save_started();
    let written = s.state().unwrap().drawing().clone();
    s.execute("storey.down", &json!({})).unwrap();
    line(&mut s, [0.0, 9.0], [1.0, 9.0]);
    s.execute("storey.up", &json!({})).unwrap();
    s.state_mut().unwrap().save_confirmed(&written);
    assert!(s.state().unwrap().is_dirty(), "the line is not in the file");
    s.undo().unwrap();
    assert!(!s.state().unwrap().is_dirty(), "as the file has it");
}

#[test]
fn a_storey_made_after_one_was_undone_shows_the_blueprint_shown_now() {
    let (mut s, _, _) = building();
    s.execute("storey.ghost", &json!({ "name": "EG" })).unwrap();
    s.execute("storey.new", &json!({ "name": "OG2" })).unwrap();
    let gone = id_of(&s, "OG2");
    s.execute("storey.ghost.toggle", &json!({})).unwrap();
    s.execute("storey.down", &json!({})).unwrap();
    s.undo().unwrap();
    assert!(s.doc().unwrap().storeys.by_name("OG2").is_none());
    s.execute("storey.new", &json!({ "name": "Roof" })).unwrap();
    assert_eq!(id_of(&s, "Roof"), gone, "the id is given out again");
    assert_eq!(s.doc().unwrap().ghost_storey, Some(id_of(&s, "EG")));
}

#[test]
fn a_view_change_in_a_lisp_routine_leaves_the_saved_drawing_known() {
    let draw = "(command \"LINE\" \"0,9\" \"1,9\" \"\")";
    for wait in [true, false] {
        let (mut s, _, _) = building();
        let st = s.state_mut().unwrap();
        st.saved = st.doc.clone();
        if wait {
            s.lisp_eval(&format!("(getpoint \"Point: \") {draw}"), false, false, Vec::new()).unwrap();
            s.execute("storey.ghost.toggle", &json!({})).unwrap();
            s.input(crate::Input::Point(cadcraft_geom::Vec2::new(1.0, 1.0))).unwrap();
        } else {
            s.lisp_eval(&format!("(command \"STOREY\" \"EG\" \"\") {draw}"), false, false, Vec::new()).unwrap();
        }
        while s.lisp_busy() {
            s.lisp_tick();
        }
        assert_eq!(s.doc().unwrap().model.len(), 3, "wait {wait}: {:?}", s.log);
        assert!(s.state().unwrap().is_dirty(), "wait {wait}");
        s.undo().unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 2, "wait {wait}");
        assert!(!s.state().unwrap().is_dirty(), "wait {wait}: as it was saved");
    }
}
