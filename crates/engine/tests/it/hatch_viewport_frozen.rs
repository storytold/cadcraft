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
