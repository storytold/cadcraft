//! Inside an MSPACE viewport HATCH and BOUNDARY trace what that viewport draws: an object, or a
//! part of a block, on a layer frozen in it ("VP Freeze") is neither a boundary nor an island
//! there. A viewport that does not freeze the layer, and the Model tab, still use it (#4481).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, HatchLoop, Space};
use cadcraft_engine::geom::Bounds2;
use serde_json::{Value, json};

/// What stands on the layer "Hidden" inside the 20 x 20 square on layer 0.
#[derive(Clone, Copy, Debug)]
enum Inner {
    /// A closed polyline.
    Rectangle,
    /// Four separate lines.
    Lines,
    /// A closed polyline that is a part of a block; the reference to it is on layer 0.
    BlockPart,
}

fn rectangle(s: &mut Session, min: f64, max: f64) -> String {
    s.execute("rectang", &json!({ "p1": [min, min], "p2": [max, max] })).unwrap()["handle"].as_str().unwrap().to_string()
}

fn hide(s: &mut Session, handles: &[String]) {
    if s.doc().unwrap().layer("Hidden").is_none() {
        s.execute("layer.new", &json!({ "name": "Hidden" })).unwrap();
    }
    s.execute("properties.set", &json!({ "handles": handles, "layer": "Hidden" })).unwrap();
}

/// Two viewports on Layout1: the first freezes "Hidden", the second freezes nothing.
fn viewports(s: &mut Session) -> (Value, Value) {
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let (freezes, shows) = (r["viewports"][0].clone(), r["viewports"][1].clone());
    s.execute("vplayer", &json!({ "handles": [freezes], "freeze": ["Hidden"] })).unwrap();
    (freezes, shows)
}

/// A 20 x 20 square on layer 0 with `inner`, from (5, 5) to (15, 15), on "Hidden".
fn nested(inner: Inner) -> Session {
    let mut s = Session::new();
    rectangle(&mut s, 0.0, 20.0);
    let parts = match inner {
        Inner::Rectangle | Inner::BlockPart => vec![rectangle(&mut s, 5.0, 15.0)],
        Inner::Lines => {
            let r = s.execute("line", &json!({ "points": [[5, 5], [15, 5], [15, 15], [5, 15], [5, 5]] })).unwrap();
            r["handles"].as_array().unwrap().iter().map(|h| h.as_str().unwrap().to_string()).collect()
        }
    };
    hide(&mut s, &parts);
    if matches!(inner, Inner::BlockPart) {
        s.execute("block", &json!({ "name": "PART", "base": [5, 5], "handles": parts })).unwrap();
    }
    s
}

/// Makes `viewport` the active one; `None` goes to the Model tab.
fn enter(s: &mut Session, viewport: Option<&Value>) {
    match viewport {
        Some(v) => s.execute("mspace", &json!({ "handle": v })).unwrap(),
        None => s.execute("layout.set", &json!({ "name": "Model" })).unwrap(),
    };
    assert_eq!(s.space(), Space::Model);
}

/// The boundary loops of the hatch a pick at `at` makes.
fn hatch(s: &mut Session, at: [f64; 2]) -> Vec<HatchLoop> {
    let r = s.execute("hatch", &json!({ "points": [at], "pattern": "ANSI31" })).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Hatch(h) => h.loops.clone(),
        k => panic!("not a hatch: {k:?}"),
    }
}

fn width(l: &HatchLoop) -> f64 {
    Bounds2::from_points(l.vertices.iter().map(|v| v.p)).width()
}

#[test]
fn an_object_frozen_in_the_viewport_is_not_an_island() {
    for inner in [Inner::Rectangle, Inner::Lines] {
        let mut s = nested(inner);
        let (freezes, shows) = viewports(&mut s);
        for (viewport, loops) in [(Some(&freezes), 1), (Some(&shows), 2), (None, 2)] {
            enter(&mut s, viewport);
            assert_eq!(hatch(&mut s, [2.0, 2.0]).len(), loops, "HATCH, {inner:?} in {viewport:?}");
            let r = s.execute("boundary", &json!({ "points": [[2, 2]] })).unwrap();
            assert_eq!(r["handles"].as_array().unwrap().len(), loops, "BOUNDARY, {inner:?} in {viewport:?}");
            s.execute("undo", &json!({})).unwrap();
        }
    }
}

#[test]
fn an_object_frozen_in_the_viewport_is_not_the_boundary_around_a_pick() {
    for inner in [Inner::Rectangle, Inner::Lines, Inner::BlockPart] {
        let mut s = nested(inner);
        let (freezes, shows) = viewports(&mut s);
        enter(&mut s, Some(&freezes));
        let through = width(&hatch(&mut s, [10.0, 10.0])[0]);
        for viewport in [Some(&shows), None] {
            enter(&mut s, viewport);
            let drawn = width(&hatch(&mut s, [10.0, 10.0])[0]);
            assert!(through > drawn + 5.0, "{inner:?}: the outer square ({through}) where the inner one ({drawn}) is not drawn");
        }
    }
}

/// The tolerance a boundary is traced with follows the size of what can bound it, so a far
/// object the viewport does not draw leaves a small circle round.
#[test]
fn a_far_object_frozen_in_the_viewport_does_not_coarsen_the_boundary() {
    let mut s = Session::new();
    s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
    let r = s.execute("line", &json!({ "points": [[1e7, 1e7], [2e7, 1e7]] })).unwrap();
    hide(&mut s, &[r["handles"][0].as_str().unwrap().to_string()]);
    let (freezes, _) = viewports(&mut s);
    enter(&mut s, Some(&freezes));
    let loops = hatch(&mut s, [4.5, 0.0]);
    assert!((width(&loops[0]) - 10.0).abs() < 0.1, "the circle's width: {}", width(&loops[0]));
}

/// A block reference with an outer square on layer 0 and an inner one on "Hidden". The hatch made
/// where only the outer one is drawn stays tied to the block.
#[test]
fn a_hatch_traced_without_a_frozen_block_part_stays_associative() {
    let mut s = Session::new();
    let (outer, inner) = (rectangle(&mut s, 0.0, 20.0), rectangle(&mut s, 5.0, 15.0));
    hide(&mut s, std::slice::from_ref(&inner));
    s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [outer, inner] })).unwrap();
    let (freezes, shows) = viewports(&mut s);
    enter(&mut s, Some(&freezes));
    let r = s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap();
    let hatch_of = |s: &Session, h: &Value| match &s.doc().unwrap().entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap().kind {
        EntityKind::Hatch(h) => h.clone(),
        k => panic!("not a hatch: {k:?}"),
    };
    let made = hatch_of(&s, &r["handle"]);
    assert!(width(&made.loops[0]) > 15.0, "the outer square");
    assert!(made.associative && made.loops.iter().all(|l| !l.sources.is_empty()), "HATCH keeps the link to the block");

    // A hatch made where the whole block is drawn follows the whole block here too: SCALE's XY Copy
    // links its copy to the copied block, and keeps that link in the viewport that hides a part.
    s.execute("undo", &json!({})).unwrap();
    enter(&mut s, Some(&shows));
    let whole = s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap()["handle"].clone();
    assert!(width(&hatch_of(&s, &whole).loops[0]) < 15.0, "the inner square");
    enter(&mut s, Some(&freezes));
    let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("scale", &json!({ "handles": handles, "base": [-100, 0], "x": 2, "y": 3, "copy": true })).unwrap();
    let hatches: Vec<_> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).collect();
    assert_eq!(hatches.len(), 2);
    assert!(hatches.iter().all(|h| h.associative), "the hatch and its scaled copy keep their links");
}

/// The tolerance the end of the command traces with follows what the viewport draws too: a part of
/// the block that lies far away and is not drawn does not break the hatch's link to the block.
#[test]
fn a_far_frozen_block_part_does_not_break_the_hatchs_link() {
    let mut s = Session::new();
    let outer = rectangle(&mut s, 0.0, 20.0);
    let r = s.execute("line", &json!({ "points": [[1e12, 0], [1e12, 1]] })).unwrap();
    let far = r["handles"][0].as_str().unwrap().to_string();
    hide(&mut s, std::slice::from_ref(&far));
    s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [outer, far] })).unwrap();
    let (freezes, _) = viewports(&mut s);
    enter(&mut s, Some(&freezes));
    let r = s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "ANSI31" })).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Hatch(made) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a hatch") };
    assert!(made.associative && made.loops.iter().all(|l| !l.sources.is_empty()), "HATCH keeps the link to the block");
}
