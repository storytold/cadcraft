//! A block reference on a layer that is off still draws what its block has on layers of their own
//! (#2942). Those parts are picked, snapped to and trimmed to; what follows the reference's
//! layer (its block's layer 0) is not drawn and gives nothing.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Attrib, Block, Common, Entity, EntityKind, Handle, Insert, Line, Space, Unknown};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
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

/// A line from 0 to 5 at `y` on `layer`, for a block or a proxy.
fn part(y: f64, layer: &str) -> Entity {
    let mut e = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(5.0, y, 0.0) }));
    e.common.layer = layer.into();
    e
}

/// A reference on INS at `x`,0 to a new block `name` of `parts`.
fn reference(s: &mut Session, name: &str, parts: Vec<Entity>, x: f64) -> Handle {
    let mut block = Block::new(name);
    parts.into_iter().for_each(|e| block.entities.push(e));
    let d = s.doc_mut().unwrap();
    d.blocks.insert(name.into(), std::sync::Arc::new(block));
    let ins = Insert { block: name.into(), insert: Vec3::new(x, 0.0, 0.0), ..Default::default() };
    d.add(&M, Common { layer: "INS".into(), ..Default::default() }, EntityKind::Insert(ins)).unwrap()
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

/// What the active viewport freezes does not cut there, and does in another viewport.
#[test]
fn a_part_frozen_in_the_viewport_does_not_cut() {
    let (mut s, ..) = session();
    let cut = Handle::parse_hex(s.execute("line", &json!({ "points": [[4, -5], [4, 8]] })).unwrap()["handles"][0].as_str().unwrap()).unwrap();
    s.execute("xline", &json!({ "base": [0, 2], "angle": 0 })).unwrap();
    // A proxy the viewport shows, one of its lines on OWN.
    let mut proxy = part(0.0, "SHOWN");
    let graphics = vec![part(4.0, "OWN"), part(-9.0, "SHOWN")];
    proxy.kind = EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
    s.execute("layer.new", &json!({ "name": "SHOWN" })).unwrap();
    reference(&mut s, "PROXY", vec![proxy], 0.0);
    // A reference on a layer that is on, but frozen in the first viewport.
    s.execute("layer.new", &json!({ "name": "HOLDER" })).unwrap();
    let held = reference(&mut s, "HELD", vec![part(3.0, "SHOWN")], 0.0);
    s.execute("properties.set", &json!({ "handles": [held.hex()], "layer": "HOLDER" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    s.execute("vplayer", &json!({ "handles": [r["viewports"][0]], "freeze": ["OWN", "HOLDER"] })).unwrap();
    // The construction line at y 2 cuts in both viewports, the line on OWN at y 5 in the second.
    let mut above = |viewport: usize| {
        s.execute("mspace", &json!({ "handle": r["viewports"][viewport] })).unwrap();
        s.execute("trim", &json!({ "handle": cut.hex(), "pick": [4, 7] })).unwrap();
        let left: Vec<f64> =
            s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.y.max(l.b.y)) } else { None }).collect();
        s.undo().unwrap();
        left
    };
    assert_eq!(above(0), vec![2.0], "OWN is frozen here");
    assert_eq!(above(1), vec![5.0]);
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

/// A proxy in the block counts by the graphics it draws, not by its own layer.
#[test]
fn a_proxy_that_draws_nothing_does_not_show_its_reference() {
    let (mut s, mixed, plain) = session();
    s.execute("erase", &json!({ "handles": [mixed.hex(), plain.hex()] })).unwrap();
    let mut add = |name: &str, layer: &str| {
        let graphics = vec![part(0.0, layer)];
        let mut proxy = part(0.0, "OWN");
        proxy.kind = EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
        reference(&mut s, name, vec![proxy], 0.0)
    };
    let (_, drawn) = (add("DARK", "INS"), add("LIT", "0"));
    s.script("SELECT ALL\n\n").unwrap();
    assert_eq!(s.selection(), [drawn]);
}

/// One look goes through at most 20,000 objects of blocks: a crowded reference on a layer that is
/// off neither hides the end of a line beside the cursor nor takes the edges of one that is on.
#[test]
fn a_crowded_reference_on_a_layer_that_is_off_takes_nothing_from_the_others() {
    let crowded = |layer: &str| {
        let (mut s, ..) = session();
        let crowd = (0..20_000).map(|i| Entity { handle: Handle(0x10_0000 + i), ..part(if i % 2 == 0 { 50.0 } else { -50.0 }, layer) }).collect();
        let h = reference(&mut s, "CROWD", crowd, 1000.0);
        let Some(EntityKind::Insert(ins)) = s.doc().unwrap().entity(h).map(|e| &e.kind) else { panic!("no reference") };
        assert_eq!(s.doc().unwrap().block(&ins.block).unwrap().entities.len(), 20_000);
        s
    };
    let mut s = crowded("0");
    insert(&mut s, "MIXED", 100.0, "INS");
    assert!(end_at(&s, 110.0, 5.0));

    let mut s = crowded("OWN");
    // Between the crowd's lines, so the box of the crowd covers the cursor.
    insert(&mut s, "PLAIN", 992.0, "OWN");
    assert!(end_at(&s, 1002.0, 0.0));
    insert(&mut s, "PLAIN", 200.0, "OWN");
    let cut = s.execute("line", &json!({ "points": [[204, -5], [204, 8]] })).unwrap()["handles"][0].clone();
    s.execute("trim", &json!({ "handle": cut, "pick": [204, -3] })).unwrap();
    let EntityKind::Line(l) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!("no line") };
    assert!(l.a.y.min(l.b.y).abs() < 1e-9, "cut at the line of the reference that is on: {l:?}");
}

/// Nor does furniture on a layer that is off inside a floor plan that is on.
#[test]
fn references_on_a_layer_that_is_off_inside_a_block_take_nothing_from_the_rest_of_it() {
    let (mut s, ..) = session();
    let numbered = |i: u64, e: Entity| Entity { handle: Handle(0x10_0000 + i), ..e };
    let chair = reference(&mut s, "CHAIR", (0..100).map(|i| numbered(i, part(0.0, "0"))).collect(), 500.0);
    let chair = Entity::clone(s.doc().unwrap().entity(chair).unwrap());
    let mut plan: Vec<Entity> = (0..200).map(|i| numbered(1000 + i, chair.clone())).collect();
    plan.push(numbered(2000, part(3.0, "OWN")));
    let plan = reference(&mut s, "PLAN", plan, 100.0);
    s.execute("properties.set", &json!({ "handles": [plan.hex()], "layer": "OWN" })).unwrap();
    assert!(end_at(&s, 105.0, 3.0));
    let cut = s.execute("line", &json!({ "points": [[102, -5], [102, 8]] })).unwrap()["handles"][0].clone();
    s.execute("trim", &json!({ "handle": cut, "pick": [102, -3] })).unwrap();
    let EntityKind::Line(l) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!("no line") };
    assert!((l.a.y.min(l.b.y) - 3.0).abs() < 1e-9, "cut at the plan's own line: {l:?}");
}

/// References to one block that differ in their attributes: each is selected by what it draws
/// itself, whichever is asked about first.
#[test]
fn references_to_one_block_are_told_apart_by_their_attributes() {
    for constant in [false, true] {
        let (mut s, mixed, plain) = session();
        s.execute("erase", &json!({ "handles": [mixed.hex(), plain.hex()] })).unwrap();
        s.execute("attdef", &json!({ "tag": "T", "default": "x", "at": [0, 0], "height": 1, "constant": constant })).unwrap();
        let def = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
        s.execute("properties.set", &json!({ "handles": [def], "layer": "OWN" })).unwrap();
        s.execute("block", &json!({ "name": "TAG", "base": [0, 0], "handles": [def], "keep": "delete" })).unwrap();
        let hs = [0.0, 20.0, 40.0].map(|x| insert(&mut s, "TAG", x, "INS"));
        // A constant attribute is drawn from the block, unless the reference has one of its own
        // under that tag, here an invisible one; any other only by the reference that has it.
        let text = json!({ "insert": { "x": 0, "y": 0, "z": 0 }, "height": 1, "value": "x" });
        let own: Attrib = serde_json::from_value(json!({ "tag": "t", "text": text, "invisible": true })).unwrap();
        let change = |e: &mut Entity| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!("no reference") };
            assert_eq!(i.attribs.is_empty(), constant);
            i.attribs = if constant { vec![own.clone()] } else { Vec::new() };
        };
        s.doc_mut().unwrap().modify_entity(hs[1], change).unwrap();
        s.script("SELECT ALL\n\n").unwrap();
        assert_eq!(s.selection(), [hs[0], hs[2]], "constant: {constant}");
    }
}
