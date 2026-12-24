//! A block reference on a layer that is off still draws what its block has on layers of their own
//! (#2942). Those parts are picked, snapped to and trimmed to; what follows the reference's
//! layer (its block's layer 0) is not drawn and gives nothing.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Space};
use cadcraft_engine::geom::{Bounds2, Vec2};
use cadcraft_engine::select;
use cadcraft_engine::snap::{self, mode};
use serde_json::json;

const M: Space = Space::Model;

fn line(s: &mut Session, y: f64, layer: &str) -> String {
    let r = s.execute("line", &json!({ "points": [[0, y], [10, y]] })).unwrap();
    let h = r["handles"][0].as_str().unwrap().to_string();
    s.execute("properties.set", &json!({ "handles": [h], "layer": layer })).unwrap();
    h
}

/// A reference to `block` at `x`,0 on `layer`.
fn insert(s: &mut Session, block: &str, x: f64, layer: &str) -> Handle {
    s.execute("insert", &json!({ "name": block, "at": [x, 0] })).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.execute("properties.set", &json!({ "handles": [h.hex()], "layer": layer })).unwrap();
    h
}

/// The layer INS is off and OWN is on. On INS: MIXED at 0,0 (a line on layer 0 at y 0, one on OWN
/// at y 5) and PLAIN at 40,0 (only the line on layer 0).
fn session() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    for name in ["INS", "OWN"] {
        s.execute("layer.new", &json!({ "name": name })).unwrap();
    }
    let zero = line(&mut s, 0.0, "0");
    s.execute("block", &json!({ "name": "PLAIN", "base": [0, 0], "handles": [zero], "keep": "delete" })).unwrap();
    let (zero, own) = (line(&mut s, 0.0, "0"), line(&mut s, 5.0, "OWN"));
    s.execute("block", &json!({ "name": "MIXED", "base": [0, 0], "handles": [zero, own], "keep": "delete" })).unwrap();
    let (mixed, plain) = (insert(&mut s, "MIXED", 0.0, "INS"), insert(&mut s, "PLAIN", 40.0, "INS"));
    s.doc_mut().unwrap().layer_mut("INS").unwrap().on = false;
    (s, mixed, plain)
}

fn end_at(s: &Session, x: f64, y: f64) -> bool {
    snap::osnap(s.doc().unwrap(), &M, Vec2::new(x + 0.05, y - 0.04), 0.5, mode::END, None, false).is_some()
}

#[test]
fn the_parts_on_layers_of_their_own_are_selected() {
    let (mut s, mixed, _) = session();
    let d = s.doc().unwrap();
    let window =
        |a: (f64, f64), b: (f64, f64), crossing| select::select_window(d, &M, Bounds2::new(Vec2::new(a.0, a.1), Vec2::new(b.0, b.1)), crossing);
    assert_eq!(select::pick(d, &M, Vec2::new(3.0, 5.0), 0.2), Some(mixed), "on the line that is drawn");
    assert_eq!(select::pick(d, &M, Vec2::new(3.0, 0.0), 0.2), None, "on the line that follows the layer that is off");
    assert_eq!(window((2.0, 4.0), (3.0, 6.0), true), vec![mixed]);
    assert!(window((2.0, -1.0), (3.0, 1.0), true).is_empty(), "a crossing over the hidden line only");
    assert_eq!(window((-1.0, 4.0), (11.0, 6.0), false), vec![mixed], "a window round all that is drawn");
    assert_eq!(select::select_fence(d, &M, &[Vec2::new(4.0, 4.0), Vec2::new(4.0, 6.0)]), vec![mixed]);
    let state = s.state().unwrap();
    assert!(state.shows(d.entity(mixed).unwrap()), "so its grips are shown");

    // ALL takes it, and not the reference that draws nothing.
    s.script("SELECT ALL\n\n").unwrap();
    assert_eq!(s.selection(), [mixed]);

    // A frozen layer hides all of it.
    s.doc_mut().unwrap().layer_mut("INS").unwrap().frozen = true;
    assert_eq!(select::pick(s.doc().unwrap(), &M, Vec2::new(3.0, 5.0), 0.2), None);
}

#[test]
fn object_snaps_and_trim_edges_take_the_same_parts() {
    let (mut s, ..) = session();
    assert!(end_at(&s, 10.0, 5.0), "the end of the line that is drawn");
    assert!(!end_at(&s, 10.0, 0.0) && !end_at(&s, 50.0, 0.0), "the ends of the lines that are not");

    // The drawn line cuts, the hidden one does not.
    s.execute("line", &json!({ "points": [[4, -5], [4, 8]] })).unwrap();
    s.execute("zoom", &json!({ "mode": "extents" })).unwrap();
    s.script("TRIM 4,-3\n\n").unwrap();
    let EntityKind::Line(l) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!("no line") };
    assert!((l.a.y.min(l.b.y) - 5.0).abs() < 1e-9 && (l.a.y.max(l.b.y) - 8.0).abs() < 1e-9, "{l:?}");
}

/// The same reference inside another block, which is on a layer that is on.
#[test]
fn a_nested_reference_on_a_layer_that_is_off_snaps_by_its_own_layers() {
    let (mut s, mixed, plain) = session();
    s.execute("erase", &json!({ "handles": [plain.hex()] })).unwrap();
    s.execute("block", &json!({ "name": "OUTER", "base": [0, 0], "handles": [mixed.hex()], "keep": "delete" })).unwrap();
    insert(&mut s, "OUTER", 100.0, "OWN");
    assert!(end_at(&s, 110.0, 5.0));
    assert!(!end_at(&s, 110.0, 0.0));

    // With the outer reference on that layer too, what it draws is found two blocks down.
    let outer = insert(&mut s, "OUTER", 200.0, "INS");
    let round = |s: &Session| select::select_window(s.doc().unwrap(), &M, Bounds2::new(Vec2::new(199.0, 4.0), Vec2::new(211.0, 6.0)), false);
    assert!(end_at(&s, 210.0, 5.0) && !end_at(&s, 210.0, 0.0));
    assert_eq!(round(&s), vec![outer]);
    s.doc_mut().unwrap().layer_mut("OWN").unwrap().on = false;
    assert!(round(&s).is_empty() && !s.state().unwrap().shows(s.doc().unwrap().entity(outer).unwrap()), "nothing of it is drawn");
}

/// A multileader draws its block on its own layer, so the block is centred with layer 0 off too.
#[test]
fn a_multileader_centres_its_block_with_layer_0_off() {
    let (mut s, ..) = session();
    let mut placed = |on: bool| {
        s.doc_mut().unwrap().layer_mut("0").unwrap().on = on;
        s.execute("mleader", &json!({ "points": [[0, 0], [20, 20]], "block": "PLAIN", "blockAttach": "center" })).unwrap();
        let EntityKind::MLeader(m) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!("no multileader") };
        m.block.as_ref().unwrap().insert.xy()
    };
    assert_eq!(placed(false), placed(true));
}

/// Layer 0 off: a reference on layer 0 itself follows the same rule, and a construction line in a
/// block counts as drawn although it takes no room.
#[test]
fn references_on_layer_0_and_construction_lines_follow_the_rule() {
    let (mut s, mixed, plain) = session();
    s.execute("xline", &json!({ "base": [0, 3], "angle": 0 })).unwrap();
    let xline = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    s.execute("properties.set", &json!({ "handles": [xline], "layer": "OWN" })).unwrap();
    s.execute("block", &json!({ "name": "ENDLESS", "base": [0, 0], "handles": [xline], "keep": "delete" })).unwrap();
    let endless = insert(&mut s, "ENDLESS", 80.0, "INS");
    s.execute("properties.set", &json!({ "handles": [mixed.hex(), plain.hex()], "layer": "0" })).unwrap();
    s.doc_mut().unwrap().layer_mut("0").unwrap().on = false;
    s.script("SELECT ALL\n\n").unwrap();
    assert_eq!(s.selection(), [mixed, endless], "not the reference that draws nothing");
    let round = Bounds2::new(Vec2::new(-1.0, 4.0), Vec2::new(11.0, 6.0));
    assert_eq!(select::select_window(s.doc().unwrap(), &M, round, false), vec![mixed], "a window round all that is drawn");
}
