//! #3569: TRIM and EXTEND take what a block reference draws as cutting and boundary edges: the
//! objects inside it, placed by the reference (insertion point, scale, rotation), nested
//! references too, and only the objects that are drawn.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Entity, EntityKind, Handle, Line};
use cadcraft_engine::geom::{Vec2, Vec3};
use serde_json::{Value, json};

/// The object a command made: its `handle`, or the first of its `handles`.
fn made(v: &Value) -> Handle {
    let hex = v["handle"].as_str().or_else(|| v["handles"][0].as_str()).unwrap_or_else(|| panic!("{v}"));
    Handle::parse_hex(hex).unwrap()
}

/// Draws a line from `a` to `b`.
fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Handle {
    made(&s.execute("line", &json!({ "points": [a, b] })).unwrap())
}

/// Makes block `name` (base point at the origin) of the objects `parts`, which leave the drawing.
fn block(s: &mut Session, name: &str, parts: &[Handle]) {
    let handles: Vec<String> = parts.iter().map(|h| h.hex()).collect();
    s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": handles, "keep": "delete" })).unwrap();
}

/// Inserts block `name` at `at`, scaled by `scale` along its axes and turned by `rotation` degrees.
fn reference(s: &mut Session, name: &str, at: [f64; 2], scale: [f64; 2], rotation: f64) -> Handle {
    made(&s.execute("insert", &json!({ "name": name, "at": at, "scale": scale, "rotation": rotation })).unwrap())
}

/// Puts `h` on layer `name`.
fn on_layer(s: &mut Session, h: Handle, name: &str) {
    s.execute("properties.set", &json!({ "handles": [h.hex()], "layer": name })).unwrap();
}

/// The ends of line `h`.
fn ends(s: &Session, h: Handle) -> (Vec2, Vec2) {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Line(l) => (l.a.xy(), l.b.xy()),
        k => panic!("{h:?} is not a line: {k:?}"),
    }
}

/// Asserts that line `h` runs from `a` to `b`.
fn assert_ends(s: &Session, h: Handle, a: [f64; 2], b: [f64; 2]) {
    let (p, q) = ends(s, h);
    assert!(p.near(Vec2::new(a[0], a[1]), 1e-9) && q.near(Vec2::new(b[0], b[1]), 1e-9), "{p:?} to {q:?}, expected {a:?} to {b:?}");
}

/// A drawing with block "B" holding the vertical line x = 50, referenced once at (20, 5), which
/// draws it at x = 70 across the X axis. Returns the reference.
fn one_reference() -> (Session, Handle) {
    let mut s = Session::new();
    let part = line(&mut s, [50.0, -10.0], [50.0, 10.0]);
    block(&mut s, "B", &[part]);
    let r = reference(&mut s, "B", [20.0, 5.0], [1.0, 1.0], 0.0);
    (s, r)
}

/// TRIM with a block reference as its only cutting edge cuts at the line the reference draws.
#[test]
fn trim_cuts_at_a_line_a_reference_draws() {
    let (mut s, r) = one_reference();
    let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [90, 0], "edges": [r.hex()] })).unwrap();
    assert_ends(&s, l, [0.0, 0.0], [70.0, 0.0]);
}

/// With no edges named every object is an edge, and a block reference is one of them.
#[test]
fn trim_with_every_object_an_edge_counts_references() {
    let (mut s, _) = one_reference();
    let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [90, 0] })).unwrap();
    assert_ends(&s, l, [0.0, 0.0], [70.0, 0.0]);
}

/// EXTEND reaches the line a block reference draws, with the reference named as the boundary
/// and with every object a boundary.
#[test]
fn extend_reaches_a_line_a_reference_draws() {
    for edges in [true, false] {
        let (mut s, r) = one_reference();
        let l = line(&mut s, [0.0, 0.0], [30.0, 0.0]);
        let mut p = json!({ "handle": l.hex(), "pick": [29, 0] });
        if edges {
            p["edges"] = json!([r.hex()]);
        }
        s.execute("extend", &p).unwrap();
        assert_ends(&s, l, [0.0, 0.0], [70.0, 0.0]);
    }
}

/// A line two references deep is an edge where both references put it: their offsets and
/// scales compose.
#[test]
fn a_nested_reference_is_placed_by_every_reference_above_it() {
    let mut s = Session::new();
    let part = line(&mut s, [50.0, -10.0], [50.0, 10.0]);
    block(&mut s, "INNER", &[part]);
    let inner = reference(&mut s, "INNER", [10.0, 0.0], [1.0, 1.0], 0.0);
    block(&mut s, "OUTER", &[inner]);
    // The line is at x = 50 in INNER, 60 in OUTER and, OUTER being twice as large along X, 125 here.
    let r = reference(&mut s, "OUTER", [5.0, 0.0], [2.0, 1.0], 0.0);
    let l = line(&mut s, [0.0, 0.0], [200.0, 0.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [190, 0], "edges": [r.hex()] })).unwrap();
    assert_ends(&s, l, [0.0, 0.0], [125.0, 0.0]);
}

/// Rotation, uneven scale and mirroring together still put the edge where the reference draws
/// it, and a line the edge does not reach is not cut.
#[test]
fn a_turned_stretched_and_mirrored_reference_cuts_where_it_draws() {
    let mut s = Session::new();
    // x = 10 for y in -10..2. Scaled by (3, -2): x = 30 for y in -4..20. Turned a quarter turn:
    // y = 30 for x in -20..4. Moved to (40, 0): y = 30 for x in 20..44.
    let part = line(&mut s, [10.0, -10.0], [10.0, 2.0]);
    block(&mut s, "B", &[part]);
    let r = reference(&mut s, "B", [40.0, 0.0], [3.0, -2.0], 90.0);
    // x = 25 is crossed only by the mirrored line: unmirrored it would span x in 36..60.
    let l = line(&mut s, [25.0, 0.0], [25.0, 100.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [25, 90], "edges": [r.hex()] })).unwrap();
    assert_ends(&s, l, [25.0, 0.0], [25.0, 30.0]);
    // An object the line does not reach is not cut by its extension.
    let past = line(&mut s, [50.0, 0.0], [50.0, 100.0]);
    assert!(s.execute("trim", &json!({ "handle": past.hex(), "pick": [50, 90], "edges": [r.hex()] })).is_err());
    assert_ends(&s, past, [50.0, 0.0], [50.0, 100.0]);
}

/// A turned reference, and a turned one with different X and Y scales, cut where they draw the
/// line, for TRIM and for EXTEND, also one level deeper.
#[test]
fn a_turned_and_unevenly_scaled_reference_cuts_where_it_draws() {
    // The line x = 10 of the block, scaled along X and turned 30 degrees about the insertion
    // point, crosses the horizontal through that point at 10 * scale / cos 30.
    let cos30 = 30.0_f64.to_radians().cos();
    for (scale, nested) in [([1.0, 1.0], false), ([1.5, 2.0], false), ([1.5, 2.0], true)] {
        let mut s = Session::new();
        let part = line(&mut s, [10.0, -10.0], [10.0, 10.0]);
        block(&mut s, "B", &[part]);
        if nested {
            let inner = reference(&mut s, "B", [0.0, 0.0], [1.0, 1.0], 0.0);
            block(&mut s, "OUTER", &[inner]);
        }
        let r = reference(&mut s, if nested { "OUTER" } else { "B" }, [0.0, 3.0], scale, 30.0);
        let l = line(&mut s, [0.0, 3.0], [40.0, 3.0]);
        s.execute("trim", &json!({ "handle": l.hex(), "pick": [39, 3], "edges": [r.hex()] })).unwrap();
        assert_ends(&s, l, [0.0, 3.0], [10.0 * scale[0] / cos30, 3.0]);
        let short = line(&mut s, [0.0, 3.0], [5.0, 3.0]);
        s.execute("extend", &json!({ "handle": short.hex(), "pick": [4, 3], "edges": [r.hex()] })).unwrap();
        assert_ends(&s, short, [0.0, 3.0], [10.0 * scale[0] / cos30, 3.0]);
    }
}

/// A reference with X scale -1 cuts on the mirrored side of its insertion point.
#[test]
fn a_mirrored_reference_cuts_on_its_mirrored_side() {
    let mut s = Session::new();
    let part = line(&mut s, [10.0, -10.0], [10.0, 10.0]);
    block(&mut s, "B", &[part]);
    let r = reference(&mut s, "B", [0.0, 3.0], [-1.0, 1.0], 0.0);
    // The only edge is at x = -10: nothing cuts the line at x = 10.
    let l = line(&mut s, [-40.0, 3.0], [40.0, 3.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [39, 3], "edges": [r.hex()] })).unwrap();
    assert_ends(&s, l, [-40.0, 3.0], [-10.0, 3.0]);
}

/// A circle in a reference with different X and Y scales cuts as the ellipse it is drawn as.
#[test]
fn a_circle_in_an_unevenly_scaled_reference_cuts_as_the_ellipse_it_draws() {
    let mut s = Session::new();
    let part = made(&s.execute("circle", &json!({ "center": [10, 0], "radius": 5 })).unwrap());
    block(&mut s, "B", &[part]);
    // Twice as wide along X: the circle is drawn as an ellipse about (10, 3) from x = 0 to 20.
    let r = reference(&mut s, "B", [-10.0, 3.0], [2.0, 1.0], 0.0);
    let l = line(&mut s, [-20.0, 3.0], [40.0, 3.0]);
    let v = s.execute("trim", &json!({ "handle": l.hex(), "pick": [10, 3], "edges": [r.hex()] })).unwrap();
    let pieces: Vec<Handle> = v["handles"].as_array().unwrap().iter().map(|h| Handle::parse_hex(h.as_str().unwrap()).unwrap()).collect();
    let mut cuts: Vec<f64> = pieces.iter().map(|h| ends(&s, *h)).map(|(a, b)| if a.x.abs() < b.x.abs() { a.x } else { b.x }).collect();
    cuts.sort_by(f64::total_cmp);
    let [left, right] = cuts.as_slice() else { panic!("{cuts:?}") };
    assert!(left.abs() < 0.01 && (right - 20.0).abs() < 0.01, "{cuts:?}");
}

/// A polyline with a width inside a reference is an edge at its centre line, not at its sides.
#[test]
fn a_wide_polyline_in_a_reference_cuts_at_its_centre_line() {
    let mut s = Session::new();
    let part = made(&s.execute("pline", &json!({ "vertices": [[10, -10], [10, 10]], "width": 2 })).unwrap());
    block(&mut s, "B", &[part]);
    let r = reference(&mut s, "B", [20.0, 5.0], [1.0, 1.0], 0.0);
    let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [90, 0], "edges": [r.hex()] })).unwrap();
    assert_ends(&s, l, [0.0, 0.0], [30.0, 0.0]);
}

/// A line in a reference that stops short of the object is no edge by default; with edges that
/// run on (EDGEMODE 1) it is one.
#[test]
fn a_part_that_stops_short_is_an_edge_only_when_edges_run_on() {
    let mut s = Session::new();
    // Drawn from y = 4 up: its extension, not the line, crosses the X axis at x = 10.
    let part = line(&mut s, [10.0, 4.0], [10.0, 12.0]);
    block(&mut s, "B", &[part]);
    let r = reference(&mut s, "B", [0.0, 0.0], [1.0, 1.0], 0.0);
    let l = line(&mut s, [0.0, 0.0], [40.0, 0.0]);
    let short = line(&mut s, [0.0, -2.0], [5.0, -2.0]);
    for edges in [json!([r.hex()]), Value::Null] {
        assert!(s.execute("trim", &json!({ "handle": l.hex(), "pick": [39, 0], "edges": edges })).is_err());
        assert!(s.execute("extend", &json!({ "handle": short.hex(), "pick": [4, -2], "edges": edges })).is_err());
    }
    assert_ends(&s, l, [0.0, 0.0], [40.0, 0.0]);
    assert_ends(&s, short, [0.0, -2.0], [5.0, -2.0]);
    // With edges that run on, it is one, as the same line outside a block is.
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [39, 0], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
    assert_ends(&s, l, [0.0, 0.0], [10.0, 0.0]);
    s.execute("extend", &json!({ "handle": short.hex(), "pick": [4, -2], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
    assert_ends(&s, short, [0.0, -2.0], [10.0, -2.0]);
}

/// A dimension inside a reference gives no edge, as a dimension outside a block gives none.
#[test]
fn a_dimension_in_a_reference_is_no_more_an_edge_than_outside_one() {
    let mut s = Session::new();
    let dim = made(&s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [50, 0], "at": [25, 20] })).unwrap());
    // The dimension draws through a block of its own, here one line along y = 20.
    let d = s.doc_mut().unwrap();
    let mut drawn = Block::new("*D1");
    drawn.entities.push(Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::new(0.0, 20.0, 0.0), b: Vec3::new(50.0, 20.0, 0.0) })));
    d.blocks.insert("*D1".into(), std::sync::Arc::new(drawn));
    d.modify_entity(dim, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some("*D1".into());
        }
    })
    .unwrap();
    // Outside a block the dimension cuts nothing, and so it cuts nothing inside a reference.
    let l = line(&mut s, [25.0, -10.0], [25.0, 100.0]);
    assert!(s.execute("trim", &json!({ "handle": l.hex(), "pick": [25, 90], "edges": [dim.hex()] })).is_err());
    block(&mut s, "B", &[dim]);
    let r = reference(&mut s, "B", [0.0, 0.0], [1.0, 1.0], 0.0);
    assert!(s.execute("trim", &json!({ "handle": l.hex(), "pick": [25, 90], "edges": [r.hex()] })).is_err());
    assert_ends(&s, l, [25.0, -10.0], [25.0, 100.0]);
}

/// Parts on a frozen layer, on a layer that is off, and hidden parts are not edges; the drawn
/// part beside them is.
#[test]
fn parts_that_are_not_drawn_are_not_edges() {
    let mut s = Session::new();
    let frozen = line(&mut s, [30.0, -10.0], [30.0, 10.0]);
    on_layer(&mut s, frozen, "FROZEN");
    let off = line(&mut s, [40.0, -10.0], [40.0, 10.0]);
    on_layer(&mut s, off, "OFF");
    let hidden = line(&mut s, [50.0, -10.0], [50.0, 10.0]);
    s.doc_mut().unwrap().modify_entity(hidden, |e| e.common.visible = false).unwrap();
    let drawn = line(&mut s, [60.0, -10.0], [60.0, 10.0]);
    block(&mut s, "B", &[frozen, off, hidden, drawn]);
    let d = s.doc_mut().unwrap();
    d.layer_mut("FROZEN").unwrap().frozen = true;
    d.layer_mut("OFF").unwrap().on = false;
    let r = reference(&mut s, "B", [0.0, 0.0], [1.0, 1.0], 0.0);
    // Picked at its start, the line loses the stretch up to the first edge: the only drawn part.
    for edges in [true, false] {
        let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
        let mut p = json!({ "handle": l.hex(), "pick": [1, 0] });
        if edges {
            p["edges"] = json!([r.hex()]);
        }
        s.execute("trim", &p).unwrap();
        assert_ends(&s, l, [60.0, 0.0], [100.0, 0.0]);
        s.execute("erase", &json!({ "handles": [l.hex()] })).unwrap();
    }
}

/// A part on layer 0 follows its reference's layer: the reference on a frozen layer is no edge.
#[test]
fn a_reference_on_a_frozen_layer_is_no_edge() {
    let mut s = Session::new();
    // The part is on layer 0, so it is drawn on each reference's layer.
    let part = line(&mut s, [0.0, -10.0], [0.0, 10.0]);
    block(&mut s, "B", &[part]);
    let frozen = reference(&mut s, "B", [30.0, 0.0], [1.0, 1.0], 0.0);
    on_layer(&mut s, frozen, "FROZEN");
    s.doc_mut().unwrap().layer_mut("FROZEN").unwrap().frozen = true;
    reference(&mut s, "B", [60.0, 0.0], [1.0, 1.0], 0.0);
    let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [1, 0] })).unwrap();
    assert_ends(&s, l, [60.0, 0.0], [100.0, 0.0]);
}

/// The highlight under the cursor in the running command shows the cut at the reference's line.
#[test]
fn the_rollover_highlight_shows_the_cut_at_a_reference() {
    let (mut s, _) = one_reference();
    let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
    s.zoom_extents().unwrap();
    s.start("trim").unwrap();
    // Quick mode: every object is an edge. The piece past the reference's line is what goes.
    let part = s.highlight(l, Vec2::new(90.0, 0.0)).expect("a part of the line is highlighted");
    let outline: Vec<Vec2> = part.iter().flat_map(|e| cadcraft_engine::select::hit_polylines(s.doc().unwrap(), e, 1e-4)).flatten().collect();
    let by_x = |a: &Vec2, b: &Vec2| a.x.total_cmp(&b.x);
    let (near, far) = (outline.iter().copied().min_by(by_x).unwrap(), outline.iter().copied().max_by(by_x).unwrap());
    assert!(near.near(Vec2::new(70.0, 0.0), 1e-6) && far.near(Vec2::new(100.0, 0.0), 1e-6), "{near:?} to {far:?}");
}

/// Asserts that line `h` runs from `a` to `b`, within `tol`: for cuts far from the edge that makes
/// them, where the last digits of the crossing are not exact.
fn assert_ends_within(s: &Session, h: Handle, a: [f64; 2], b: [f64; 2], tol: f64) {
    let (p, q) = ends(s, h);
    assert!(p.near(Vec2::new(a[0], a[1]), tol) && q.near(Vec2::new(b[0], b[1]), tol), "{p:?} to {q:?}, expected {a:?} to {b:?}");
}

/// With edges that run on, a line in a reference a thousand times smaller than its block still
/// runs on as far as the same line outside a block: it cuts, and is a boundary for, an object
/// half a million units away. Also through two references that make it that small together.
#[test]
fn a_run_on_edge_in_a_small_reference_reaches_as_far_as_outside_a_block() {
    for nested in [false, true] {
        let mut s = Session::new();
        let part = line(&mut s, [10.0, 4.0], [10.0, 12.0]);
        block(&mut s, "B", &[part]);
        // Drawn at x = 0.01 either way, from y = 0.004 to 0.012.
        let r = if nested {
            let inner = reference(&mut s, "B", [0.0, 0.0], [0.01, 0.01], 0.0);
            block(&mut s, "OUTER", &[inner]);
            reference(&mut s, "OUTER", [0.0, 0.0], [0.1, 0.1], 0.0)
        } else {
            reference(&mut s, "B", [0.0, 0.0], [0.001, 0.001], 0.0)
        };
        let l = line(&mut s, [-1.0, -5e5], [1.0, -5e5]);
        s.execute("trim", &json!({ "handle": l.hex(), "pick": [0.9, -5e5], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
        assert_ends_within(&s, l, [-1.0, -5e5], [0.01, -5e5], 1e-6);
        let short = line(&mut s, [-1.0, -6e5], [-0.5, -6e5]);
        s.execute("extend", &json!({ "handle": short.hex(), "pick": [-0.6, -6e5], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
        assert_ends_within(&s, short, [-1.0, -6e5], [0.01, -6e5], 1e-6);
    }
}

/// The run-on of a line in a small reference follows the line as the reference draws it: turned,
/// mirrored and scaled differently along X and Y, where its direction is not the block's.
#[test]
fn a_run_on_edge_in_a_small_uneven_reference_runs_along_the_drawn_line() {
    // x = 10 for y in 4..12. Scaled by (0.001, -0.002) and turned a quarter turn: y = 0.01 for
    // x in 0.008..0.024.
    let mut s = Session::new();
    let part = line(&mut s, [10.0, 4.0], [10.0, 12.0]);
    block(&mut s, "B", &[part]);
    let r = reference(&mut s, "B", [0.0, 0.0], [0.001, -0.002], 90.0);
    let l = line(&mut s, [5e5, -1.0], [5e5, 1.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [5e5, 0.9], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
    assert_ends_within(&s, l, [5e5, -1.0], [5e5, 0.01], 1e-6);
    // A slanted line, twice as tall as wide once drawn: it passes y = 1e6 at x = 5e5.
    let mut s = Session::new();
    let part = line(&mut s, [0.0, 0.0], [10.0, 10.0]);
    block(&mut s, "S", &[part]);
    let r = reference(&mut s, "S", [0.0, 0.0], [0.001, 0.002], 0.0);
    let l = line(&mut s, [5e5 - 1.0, 1e6], [5e5 + 1.0, 1e6]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [5e5 + 0.9, 1e6], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
    assert_ends_within(&s, l, [5e5 - 1.0, 1e6], [5e5, 1e6], 1e-3);
}

/// The end segments of an open polyline in a small reference run on as far as outside a block.
#[test]
fn a_run_on_polyline_end_in_a_small_reference_reaches_as_far_as_outside_a_block() {
    let mut s = Session::new();
    let part = made(&s.execute("pline", &json!({ "vertices": [[10, 4], [10, 12], [20, 12]] })).unwrap());
    block(&mut s, "B", &[part]);
    let r = reference(&mut s, "B", [0.0, 0.0], [0.001, 0.001], 0.0);
    // The first segment runs on down x = 0.01, the last one along y = 0.012.
    let below = line(&mut s, [-1.0, -5e5], [1.0, -5e5]);
    s.execute("trim", &json!({ "handle": below.hex(), "pick": [0.9, -5e5], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
    assert_ends_within(&s, below, [-1.0, -5e5], [0.01, -5e5], 1e-6);
    let beside = line(&mut s, [5e5, -1.0], [5e5, 1.0]);
    s.execute("trim", &json!({ "handle": beside.hex(), "pick": [5e5, 0.9], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
    assert_ends_within(&s, beside, [5e5, -1.0], [5e5, 0.012], 1e-6);
}

/// In a reference a million times larger than its block a line runs on no farther than the same
/// line outside a block does: an object neither reaches is cut by neither.
#[test]
fn a_run_on_edge_in_a_large_reference_reaches_no_farther_than_outside_a_block() {
    let mut s = Session::new();
    let part = line(&mut s, [10.0, 4.0], [10.0, 12.0]);
    block(&mut s, "B", &[part]);
    // Drawn at x = 1e7 from y = 4e6 to 1.2e7, as the line beside it outside a block.
    let r = reference(&mut s, "B", [0.0, 0.0], [1e6, 1e6], 0.0);
    let plain = line(&mut s, [1e7, 4e6], [1e7, 1.2e7]);
    let l = line(&mut s, [1e7 - 1e3, -1e10], [1e7 + 1e3, -1e10]);
    for edge in [plain, r] {
        assert!(s.execute("trim", &json!({ "handle": l.hex(), "pick": [1e7 + 900.0, -1e10], "edges": [edge.hex()], "edgeMode": "extend" })).is_err());
    }
    // Both reach an object within their run-on.
    let near = line(&mut s, [1e7 - 1e3, -1e7], [1e7 + 1e3, -1e7]);
    s.execute("trim", &json!({ "handle": near.hex(), "pick": [1e7 + 900.0, -1e7], "edges": [r.hex()], "edgeMode": "extend" })).unwrap();
    assert_ends_within(&s, near, [1e7 - 1e3, -1e7], [1e7, -1e7], 1e-3);
}

/// A drawing whose block "TINY" holds `part` alone, referenced at the origin with `scale` on both
/// axes. Returns the reference. The part goes into the block as it is, however small.
fn one_part_reference(part: EntityKind, scale: f64) -> (Session, Handle) {
    use cadcraft_engine::doc::{Common, Insert, Space};
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut blk = Block::new("TINY");
    blk.entities.push(Entity::new(d.new_handle(), part));
    d.blocks.insert("TINY".into(), std::sync::Arc::new(blk));
    let insert = Insert { block: "TINY".into(), scale: Vec3::new(scale, scale, 1.0), ..Insert::default() };
    let r = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
    (s, r)
}

/// A construction line and a ray in a reference keep their direction however small or large the
/// reference draws them: along the X axis they cut a line that crosses it, as the same object
/// outside a block does.
#[test]
fn an_endless_line_in_a_very_small_or_large_reference_still_cuts() {
    use cadcraft_engine::doc::RayLine;
    let along_x = RayLine { base: Vec3::ZERO, dir: Vec3::new(1.0, 0.0, 0.0) };
    for scale in [1e-10, 1e-6, 1.0, 1e6, 1e10] {
        for part in [EntityKind::XLine(along_x.clone()), EntityKind::Ray(along_x.clone())] {
            let (mut s, r) = one_part_reference(part, scale);
            let l = line(&mut s, [1.0, -5.0], [1.0, 5.0]);
            s.execute("trim", &json!({ "handle": l.hex(), "pick": [1, 4], "edges": [r.hex()] })).unwrap_or_else(|e| panic!("scale {scale}: {e}"));
            assert_ends(&s, l, [1.0, -5.0], [1.0, 0.0]);
        }
    }
}

/// With edges that run on, a line too short to have a direction by the drawing tolerance in its
/// block runs on once a large reference draws it long: from (0, 0) to (1, 0) it reaches a line
/// at x = 2. A line drawn that short by a small reference runs on too.
#[test]
fn a_run_on_edge_runs_along_the_placed_line_however_short_it_is_in_its_block() {
    for (len, scale) in [(1e-10, 1e10), (1e-12, 1e12), (1.0, 1e-10), (1.0, 1.0)] {
        let part = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(len, 0.0, 0.0) });
        let (mut s, r) = one_part_reference(part, scale);
        let l = line(&mut s, [2.0, -5.0], [2.0, 5.0]);
        s.execute("trim", &json!({ "handle": l.hex(), "pick": [2, 4], "edges": [r.hex()], "edgeMode": "extend" }))
            .unwrap_or_else(|e| panic!("length {len}, scale {scale}: {e}"));
        assert_ends(&s, l, [2.0, -5.0], [2.0, 0.0]);
    }
}

/// A drawing with a proxy whose graphics are four vertical lines across the X axis: at x = 30 on
/// a layer that is off, at x = 40 on a frozen layer, at x = 50 hidden, and at x = 60 on layer 0,
/// the only one drawn. `in_block`: the proxy is the one part of a block referenced at the origin,
/// else it is in the drawing itself. Returns the reference or the proxy.
fn proxy_with_one_drawn_graphic(in_block: bool) -> (Session, Handle) {
    use cadcraft_engine::doc::{Common, Insert, Space, Unknown};
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    for (name, on, frozen) in [("OFF", false, false), ("FROZEN", true, true)] {
        d.ensure_layer(name);
        let l = d.layer_mut(name).unwrap();
        (l.on, l.frozen) = (on, frozen);
    }
    let graphic = |x: f64, layer: &str, visible: bool| {
        let mut g = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(x, -10.0, 0.0), b: Vec3::new(x, 10.0, 0.0) }));
        g.common.layer = layer.into();
        g.common.visible = visible;
        g
    };
    let graphics = vec![graphic(30.0, "OFF", true), graphic(40.0, "FROZEN", true), graphic(50.0, "0", false), graphic(60.0, "0", true)];
    let proxy = EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
    let h = if in_block {
        let mut blk = Block::new("PROXIES");
        blk.entities.push(Entity::new(d.new_handle(), proxy));
        d.blocks.insert("PROXIES".into(), std::sync::Arc::new(blk));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "PROXIES".into(), ..Insert::default() })).unwrap()
    } else {
        d.add(&Space::Model, Common::default(), proxy).unwrap()
    };
    (s, h)
}

/// A proxy is an edge by the graphics it draws: those on a layer that is off or frozen and the
/// hidden ones cut nothing and stop nothing, in a block reference and in the drawing itself, with
/// the edge named and with every object an edge.
#[test]
fn proxy_graphics_that_are_not_drawn_are_not_edges() {
    let mut wrong = Vec::new();
    for (in_block, named) in [(true, true), (true, false), (false, true), (false, false)] {
        let (mut s, edge) = proxy_with_one_drawn_graphic(in_block);
        let edges = if named { json!([edge.hex()]) } else { Value::Null };
        // Picked at its start, the line loses the stretch up to the first edge: the drawn graphic.
        let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
        s.execute("trim", &json!({ "handle": l.hex(), "pick": [1, 0], "edges": edges })).unwrap();
        let (a, b) = ends(&s, l);
        if !(a.near(Vec2::new(60.0, 0.0), 1e-9) && b.near(Vec2::new(100.0, 0.0), 1e-9)) {
            wrong.push(format!("trim, in a block {in_block}, named {named}: {a:?} to {b:?}"));
        }
        s.execute("erase", &json!({ "handles": [l.hex()] })).unwrap();
        // The first boundary a line running towards them reaches is the drawn graphic too.
        let short = line(&mut s, [0.0, -2.0], [5.0, -2.0]);
        s.execute("extend", &json!({ "handle": short.hex(), "pick": [4, -2], "edges": edges })).unwrap();
        let (a, b) = ends(&s, short);
        if !(a.near(Vec2::new(0.0, -2.0), 1e-9) && b.near(Vec2::new(60.0, -2.0), 1e-9)) {
            wrong.push(format!("extend, in a block {in_block}, named {named}: {a:?} to {b:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// One look for edges stays inside one bound on the objects it visits in block references,
/// however many references the drawing has: with far more references than the bound allows, the
/// edge in the first reference still cuts and the edge in the last one is no edge. (Each
/// reference had the whole bound to itself, so the walk over all of them had none.)
#[test]
fn the_look_for_edges_in_references_is_bounded_over_all_of_them() {
    use cadcraft_engine::doc::{Common, Insert, Space};
    let (mut s, _) = one_reference();
    let d = s.doc_mut().unwrap();
    let at = |x: f64, y: f64| EntityKind::Insert(Insert { block: "B".into(), insert: Vec3::new(x, y, 0.0), ..Insert::default() });
    // The references between the two draw their line far above the X axis, where it cuts nothing.
    for _ in 0..30_000 {
        d.add(&Space::Model, Common::default(), at(0.0, 1000.0)).unwrap();
    }
    // The last reference draws the block's line at x = 40, nearer the pick than the first one's.
    d.add(&Space::Model, Common::default(), at(-10.0, 0.0)).unwrap();
    let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
    s.execute("trim", &json!({ "handle": l.hex(), "pick": [10, 0] })).unwrap();
    assert_ends(&s, l, [70.0, 0.0], [100.0, 0.0]);
}

/// A drawing with six references to block "PROXY", whose one object is a proxy that draws the
/// vertical line x = 50 across the X axis and 5,000 short lines far above it. The first reference
/// draws the vertical line at x = 70 and the last one at x = 40; the four between draw theirs far
/// above the X axis. The graphics of the six are more than one look for edges may visit.
/// `drawn`: whether the short lines are drawn, or hidden (the vertical line always is drawn).
fn references_to_a_proxy_with_many_graphics(drawn: bool) -> Session {
    use cadcraft_engine::doc::{Common, Insert, Space, Unknown};
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let graphic =
        |a: [f64; 2], b: [f64; 2]| Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(a[0], a[1], 0.0), b: Vec3::new(b[0], b[1], 0.0) }));
    let mut graphics = vec![graphic([50.0, -10.0], [50.0, 10.0])];
    graphics.extend((0..5_000).map(|i| {
        let mut g = graphic([f64::from(i), 1000.0], [f64::from(i), 1001.0]);
        g.common.visible = drawn;
        g
    }));
    let mut blk = Block::new("PROXY");
    blk.entities.push(Entity::new(d.new_handle(), EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics })));
    d.blocks.insert("PROXY".into(), std::sync::Arc::new(blk));
    for at in [[20.0, 0.0], [0.0, 2000.0], [0.0, 2000.0], [0.0, 2000.0], [0.0, 2000.0], [-10.0, 0.0]] {
        let insert = Insert { block: "PROXY".into(), insert: Vec3::new(at[0], at[1], 0.0), ..Insert::default() };
        d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
    }
    s
}

/// The graphics of a proxy count toward the same bound: a proxy inside a block comes as one
/// object, but the look goes through every graphic it holds, in every reference, to take the
/// drawn ones. With a few references to a block whose proxy holds thousands of graphics, the edge
/// in the first reference is still an edge and the edge in the last one, reached after the bound
/// is spent, is none: for TRIM, for EXTEND and for the highlight under the cursor, which looks
/// for edges on every move, and whether those graphics are drawn or hidden.
#[test]
fn the_graphics_of_a_proxy_in_references_count_toward_the_bound() {
    let mut wrong = Vec::new();
    for drawn in [true, false] {
        // TRIM: the pick is left of both lines; the cut is at the first reference's, the farther one.
        let mut s = references_to_a_proxy_with_many_graphics(drawn);
        let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
        s.execute("trim", &json!({ "handle": l.hex(), "pick": [10, 0] })).unwrap();
        let (a, b) = ends(&s, l);
        if !(a.near(Vec2::new(70.0, 0.0), 1e-9) && b.near(Vec2::new(100.0, 0.0), 1e-9)) {
            wrong.push(format!("trim, drawn {drawn}: {a:?} to {b:?}"));
        }
        // EXTEND: the line grows to the right, past x = 40, to the first reference's line.
        let mut s = references_to_a_proxy_with_many_graphics(drawn);
        let l = line(&mut s, [0.0, 0.0], [30.0, 0.0]);
        s.execute("extend", &json!({ "handle": l.hex(), "pick": [29, 0] })).unwrap();
        let (a, b) = ends(&s, l);
        if !(a.near(Vec2::new(0.0, 0.0), 1e-9) && b.near(Vec2::new(70.0, 0.0), 1e-9)) {
            wrong.push(format!("extend, drawn {drawn}: {a:?} to {b:?}"));
        }
        // The highlight in the running TRIM: the piece a click at x = 10 removes ends at x = 70.
        let mut s = references_to_a_proxy_with_many_graphics(drawn);
        let l = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
        s.zoom_extents().unwrap();
        s.start("trim").unwrap();
        let part = s.highlight(l, Vec2::new(10.0, 0.0)).expect("a part of the line is highlighted");
        let outline: Vec<Vec2> = part.iter().flat_map(|e| cadcraft_engine::select::hit_polylines(s.doc().unwrap(), e, 1e-4)).flatten().collect();
        let by_x = |a: &Vec2, b: &Vec2| a.x.total_cmp(&b.x);
        let (near, far) = (outline.iter().copied().min_by(by_x).unwrap(), outline.iter().copied().max_by(by_x).unwrap());
        if !(near.near(Vec2::new(0.0, 0.0), 1e-6) && far.near(Vec2::new(70.0, 0.0), 1e-6)) {
            wrong.push(format!("highlight, drawn {drawn}: {near:?} to {far:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
