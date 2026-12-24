//! What a file keeps about a hatch path that isn't closed (`HatchLoop::open`, `Hatch::open_loops`)
//! stays true when commands change the hatch or the objects its paths came from.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::{Common, EntityKind, Handle, Hatch, HatchLoop, HatchOpenLoop, Space};
use cadcraft_engine::geom::{Bounds2, PolyVertex, Vec2};
use cadcraft_engine::select::{pick, select_fence, select_window};
use cadcraft_engine::snap::{mode, osnap};
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn hatch(s: &Session, h: Handle) -> Hatch {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Hatch(x) => x.clone(),
        k => panic!("not a hatch: {k:?}"),
    }
}

fn change(s: &mut Session, h: Handle, edit: impl Fn(&mut Hatch)) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Hatch(x) = &mut e.kind {
                edit(x);
            }
        })
        .unwrap();
}

/// A hatched 10 x 10 square and a break line beside it that gave the hatch a path not closed:
/// square, break line, hatch.
fn drawing() -> (Session, [Handle; 3]) {
    let mut s = Session::new();
    let square = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let square = handle(&square["handle"]);
    let line = s.execute("line", &json!({ "points": [[20, 0], [20, 10]] })).unwrap();
    let line = handle(&line["handles"][0]);
    let h = handle(&s.execute("hatch", &json!({ "handles": [square.hex()] })).unwrap()["handle"]);
    change(&mut s, h, |x| {
        assert!(x.associative && !x.loops[0].sources.is_empty());
        x.open_loops.push(HatchOpenLoop {
            edges: vec![vec![PolyVertex::new(Vec2::new(20.0, 0.0)), PolyVertex::new(Vec2::new(20.0, 10.0))]],
            polyline: None,
            boundary_flags: 33,
            sources: vec![line],
        });
    });
    (s, [square, line, h])
}

/// A path read as stored open, with its last side drawn by its repeated point, is traced again from
/// its closed boundary object: the last side must not go.
#[test]
fn a_path_filled_again_from_its_object_keeps_its_last_side() {
    let (mut s, [square, _, h]) = drawing();
    change(&mut s, h, |x| {
        let first = x.loops[0].vertices[0];
        x.loops[0].vertices.push(first);
        x.loops[0].open = true;
    });
    s.execute("move", &json!({ "handles": [square.hex()], "from": [0, 0], "to": [3, 0] })).unwrap();
    let l = &hatch(&s, h).loops[0];
    assert!(l.vertices.iter().all(|v| v.p.x >= 2.9), "the hatch followed its boundary");
    let (first, last) = (l.vertices[0].p, l.vertices[l.vertices.len() - 1].p);
    assert!(!l.open || first.near(last, 1e-9), "stored open with {} points and no last side", l.vertices.len());
}

/// HATCHGENERATEBOUNDARY draws a closed polyline, so the point that repeats the first one to draw
/// the last side of a path stored open is not a corner of it.
#[test]
fn a_generated_boundary_has_no_repeated_corner() {
    let (mut s, [_, _, h]) = drawing();
    change(&mut s, h, |x| {
        let first = x.loops[0].vertices[0];
        x.loops[0].vertices.push(first);
        x.loops[0].open = true;
    });
    let made = s.execute("hatchgenerateboundary", &json!({ "handles": [h.hex()] })).unwrap();
    let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(handle(&made["handles"][0])).unwrap().kind else { panic!("{made}") };
    assert!(p.closed);
    assert_eq!(p.vertices.len(), 4);
    assert_eq!(hatch(&s, h).loops[0].vertices.len(), 5, "the hatch keeps its path as stored");
}

#[test]
fn a_command_that_leaves_the_path_and_its_object_alone_keeps_the_link() {
    let (mut s, [square, line, h]) = drawing();
    s.execute("move", &json!({ "handles": [square.hex()], "from": [0, 0], "to": [3, 0] })).unwrap();
    s.execute("line", &json!({ "points": [[50, 0], [60, 0]] })).unwrap();
    let x = hatch(&s, h);
    assert!(x.associative);
    assert_eq!(x.open_loops[0].sources, [line]);
}

#[test]
fn moving_everything_keeps_the_link() {
    let (mut s, [square, line, h]) = drawing();
    s.execute("move", &json!({ "handles": [square.hex(), line.hex(), h.hex()], "from": [0, 0], "to": [3, 1] })).unwrap();
    let x = hatch(&s, h);
    assert!(x.associative);
    assert_eq!((x.open_loops[0].sources.as_slice(), x.open_loops[0].edges[0][0].p), (&[line][..], Vec2::new(23.0, 1.0)));
}

/// The path isn't traced again, so once its object goes elsewhere it no longer comes from it.
#[test]
fn an_edited_or_erased_object_ends_the_link_of_its_path() {
    let edits: [(&str, Value); 3] = [
        ("move", json!({ "from": [0, 0], "to": [3, 0] })),
        ("rotate", json!({ "base": [0, 0], "angle": 30 })),
        ("erase", json!({})),
    ];
    for (command, args) in edits {
        for closed_path in [true, false] {
            let (mut s, [_, line, h]) = drawing();
            if !closed_path {
                change(&mut s, h, |x| x.loops.clear());
            }
            let mut args = args.clone();
            args["handles"] = json!([line.hex()]);
            s.execute(command, &args).unwrap();
            let x = hatch(&s, h);
            assert!(x.open_loops[0].sources.is_empty(), "{command}, {closed_path}: {:?}", x.open_loops[0].sources);
            assert_eq!(x.open_loops[0].edges[0][0].p, Vec2::new(20.0, 0.0), "the path itself stays");
            // The closed path is still linked to the square; a hatch with no link left says so.
            assert_eq!(x.associative, closed_path, "{command}");
        }
    }
}

#[test]
fn a_hatch_moved_away_on_its_own_ends_the_link_of_its_path() {
    let (mut s, [.., h]) = drawing();
    change(&mut s, h, |x| x.loops.clear());
    s.execute("move", &json!({ "handles": [h.hex()], "from": [0, 0], "to": [3, 0] })).unwrap();
    let x = hatch(&s, h);
    assert!(x.open_loops[0].sources.is_empty() && !x.associative);
}

#[test]
fn a_copy_is_not_linked_to_the_object_of_the_first_path() {
    for paste in [false, true] {
        for closed_path in [true, false] {
            let (mut s, [square, line, h]) = drawing();
            if !closed_path {
                change(&mut s, h, |x| x.loops.clear());
            }
            let all = json!([square.hex(), line.hex(), h.hex()]);
            let new: Vec<Handle> = if paste {
                s.execute("copyclip", &json!({ "handles": all })).unwrap();
                s.execute("pasteclip", &json!({ "at": [100, 100] })).unwrap();
                s.doc().unwrap().model.iter().map(|e| e.handle).skip(3).collect()
            } else {
                s.execute("copy", &json!({ "handles": all, "delta": [100, 100] })).unwrap();
                s.doc().unwrap().model.iter().map(|e| e.handle).skip(3).collect()
            };
            let copy = new.into_iter().find(|n| matches!(s.doc().unwrap().entity(*n).unwrap().kind, EntityKind::Hatch(_))).unwrap();
            let x = hatch(&s, copy);
            // Neither COPY nor a paste links a copied hatch to the copied objects, closed path or not.
            assert!(x.open_loops[0].sources.is_empty() && !x.associative, "paste {paste}, {closed_path}: {:?}", x.open_loops[0].sources);
            assert_eq!(hatch(&s, h).open_loops[0].sources, [line], "the first hatch keeps its link");
        }
    }
}

/// A block reference has one grip, at its insertion point: turned about it, the reference is
/// elsewhere though its grips are not.
#[test]
fn a_reference_turned_about_its_insertion_point_ends_the_link() {
    let (mut s, [_, line, h]) = drawing();
    s.execute("block", &json!({ "name": "BREAK", "base": [20, 0], "handles": [line.hex()], "keep": "delete" })).unwrap();
    let r = handle(&s.execute("insert", &json!({ "name": "BREAK", "at": [20, 0] })).unwrap()["handle"]);
    change(&mut s, h, |x| x.open_loops[0].sources = vec![r]);
    s.execute("line", &json!({ "points": [[50, 0], [60, 0]] })).unwrap();
    assert_eq!(hatch(&s, h).open_loops[0].sources, [r], "linked to the reference");
    s.execute("rotate", &json!({ "handles": [r.hex()], "base": [20, 0], "angle": 30 })).unwrap();
    assert!(hatch(&s, h).open_loops[0].sources.is_empty());
}

/// Mirrored about its own line a straight path keeps its points, but the reference it came from is
/// turned over.
#[test]
fn mirroring_everything_about_the_path_keeps_the_link() {
    let (mut s, [square, line, h]) = drawing();
    s.execute("block", &json!({ "name": "BREAK", "base": [20, 0], "handles": [line.hex()], "keep": "delete" })).unwrap();
    let r = handle(&s.execute("insert", &json!({ "name": "BREAK", "at": [20, 0] })).unwrap()["handle"]);
    change(&mut s, h, |x| x.open_loops[0].sources = vec![r]);
    let all = json!([square.hex(), r.hex(), h.hex()]);
    s.execute("mirror", &json!({ "handles": all, "p1": [20, 0], "p2": [20, 1], "erase": true })).unwrap();
    assert_eq!(hatch(&s, h).open_loops[0].sources, [r]);
}

/// A cut in a multiline is measured in lengths: one shorter by 2 pi is another cut, not the same angle.
#[test]
fn a_multiline_cut_shorter_by_a_full_turn_ends_the_link() {
    let (mut s, [.., h]) = drawing();
    let args = json!({ "points": [[0, 30], [20, 30]], "justification": "zero", "scale": 2 });
    let m = handle(&s.execute("mline", &args).unwrap()["handle"]);
    s.execute("mledit", &json!({ "tool": "ca", "handle": m.hex(), "p1": [2, 30], "p2": [10, 30] })).unwrap();
    change(&mut s, h, |x| x.open_loops[0].sources = vec![m]);
    let from = 10.0 - std::f64::consts::TAU;
    s.execute("mledit", &json!({ "tool": "wa", "handle": m.hex(), "p1": [from, 30], "p2": [12, 30] })).unwrap();
    assert!(hatch(&s, h).open_loops[0].sources.is_empty());
}

#[test]
fn turning_mirroring_or_scaling_everything_keeps_the_link() {
    let edits: [(&str, Value); 3] = [
        ("rotate", json!({ "base": [0, 0], "angle": 30 })),
        ("mirror", json!({ "p1": [0, 0], "p2": [1, 3], "erase": true })),
        ("scale", json!({ "base": [1, 1], "factor": 2 })),
    ];
    for (command, args) in edits {
        for bulge in [0.0, 0.5] {
            let (mut s, [square, line, h]) = drawing();
            change(&mut s, h, |x| x.open_loops[0].edges[0][0].bulge = bulge);
            let mut args = args.clone();
            args["handles"] = json!([square.hex(), line.hex(), h.hex()]);
            s.execute(command, &args).unwrap();
            let x = hatch(&s, h);
            assert_ne!(x.open_loops[0].edges[0][1].p, Vec2::new(20.0, 10.0), "{command}: the path went along");
            assert_eq!(x.open_loops[0].sources, [line], "{command}, bulge {bulge}");
            assert!(x.associative, "{command}");
        }
    }
}

#[test]
fn a_lisp_edit_of_the_object_ends_the_link() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    for (edit, linked) in [("(subst (list 11 30.0 10.0 0.0) (assoc 11 d) d)", false), ("(append d (list (cons 62 1)))", true)] {
        let (mut s, [_, line, h]) = drawing();
        let was = s.doc().unwrap().entity(line).unwrap().clone();
        // Typed: the `lisp` command would run the pass of every command.
        s.cmdline(&format!("(progn (setq d (entget (handent \"{}\"))) (entmod {edit}))", line.hex())).unwrap();
        assert_ne!(*s.doc().unwrap().entity(line).unwrap(), was, "entmod changed the line: {edit}");
        let want: &[Handle] = if linked { &[line] } else { &[] };
        assert_eq!(hatch(&s, h).open_loops[0].sources, want, "{edit}");
    }
}

fn copied(s: &Session, first: Handle) -> Hatch {
    let new = s.doc().unwrap().model.iter().find(|e| e.handle != first && matches!(e.kind, EntityKind::Hatch(_)));
    hatch(s, new.expect("a copy of the hatch").handle)
}

/// Under unequal factors an arc is an elliptical arc, which a bulge can't hold.
#[test]
fn an_unequal_scale_copy_keeps_the_shape_of_a_curved_path() {
    for polyline in [None, Some(true)] {
        let (mut s, [square, line, h]) = drawing();
        change(&mut s, h, |x| {
            let l = &mut x.open_loops[0];
            l.polyline = polyline;
            // A half circle about 20,5; closed, its other half too.
            l.edges[0][0].bulge = 1.0;
            l.edges[0][1].bulge = if polyline.is_some() { 1.0 } else { 0.0 };
        });
        s.execute("scale", &json!({ "handles": [square.hex(), line.hex(), h.hex()], "base": [0, 0], "x": 2, "y": 1, "copy": true })).unwrap();
        let x = copied(&s, h);
        let e = &x.open_loops[0].edges[0];
        assert!(e.iter().all(|v| v.bulge == 0.0), "{polyline:?}: {e:?}");
        assert!(e.len() > 8, "{polyline:?}: {} points", e.len());
        for v in e {
            let r = ((v.p.x - 40.0) / 10.0).powi(2) + ((v.p.y - 5.0) / 5.0).powi(2);
            assert!((r - 1.0).abs() < 1e-6, "{polyline:?}: {:?} is off the ellipse", v.p);
        }
        let right = e.iter().any(|v| v.p.x > 49.0);
        let left = e.iter().any(|v| v.p.x < 31.0);
        assert_eq!(right && left, polyline.is_some(), "both halves only of the closed path");
    }
}

#[test]
fn an_unequal_scale_copy_past_the_number_range_changes_nothing() {
    let (mut s, [square, line, h]) = drawing();
    change(&mut s, h, |x| {
        x.open_loops[0].edges[0] = vec![PolyVertex::new(Vec2::new(1e308, 0.0)), PolyVertex::new(Vec2::new(1.1e308, 0.0))];
    });
    let args = json!({ "handles": [square.hex(), line.hex(), h.hex()], "base": [0, 0], "x": 2, "y": 1, "copy": true });
    let r = s.execute("scale", &args);
    assert_eq!(s.doc().unwrap().model.iter().count(), 3, "no copy was made");
    assert!(r.is_err());
}

#[test]
fn an_unequal_scale_copy_of_some_of_a_paths_objects_is_not_linked() {
    let (mut s, [square, line, h]) = drawing();
    let other = handle(&s.execute("line", &json!({ "points": [[20, 10], [25, 10]] })).unwrap()["handles"][0]);
    change(&mut s, h, |x| x.open_loops[0].sources = vec![line, other]);
    for (all, links) in [(false, 0), (true, 2)] {
        let mut handles = vec![square.hex(), line.hex(), h.hex()];
        if all {
            handles.push(other.hex());
        }
        s.execute("scale", &json!({ "handles": handles, "base": [0, 0], "x": 2, "y": 1, "copy": true })).unwrap();
        let x = copied(&s, h);
        assert_eq!(x.open_loops[0].sources.len(), links, "all selected: {all}");
        s.execute("undo", &json!({})).unwrap();
    }
}

const RING: [(f64, f64); 4] = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
/// Stored as open: no side from (2, 8) back to (2, 2).
const CUP: [(f64, f64); 4] = [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)];

fn path(at: &[(f64, f64)], open: bool) -> HatchLoop {
    let vertices = at.iter().map(|(x, y)| PolyVertex::new(Vec2::new(*x, *y))).collect();
    HatchLoop { vertices, outer: true, boundary_flags: None, open, sources: Vec::new() }
}

/// A drawing of one solid hatch with these paths.
fn solid(loops: Vec<HatchLoop>, open_loops: Vec<HatchOpenLoop>) -> (Session, Handle) {
    let (first, [_, _, h]) = drawing();
    let mut s = Session::new();
    let kind = Hatch { pattern: "SOLID".into(), solid: true, associative: false, loops, open_loops, ..hatch(&first, h) };
    let h = s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Hatch(kind)).unwrap();
    (s, h)
}

/// The object a click at (x, y) finds.
fn click(s: &Session, x: f64, y: f64) -> Option<Handle> {
    pick(s.doc().unwrap(), &Space::Model, Vec2::new(x, y), 0.1)
}

/// The objects a box selection finds.
fn boxed(s: &Session, (x0, y0): (f64, f64), (x1, y1): (f64, f64), crossing: bool) -> Vec<Handle> {
    select_window(s.doc().unwrap(), &Space::Model, Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1)), crossing)
}

/// AREA and a click take the fill as it is drawn: a path that isn't closed cuts nothing out of it.
#[test]
fn area_and_picking_leave_out_a_path_that_is_not_closed() {
    let (mut s, h) = solid(vec![path(&RING, false), path(&CUP, true)], Vec::new());
    let r = s.execute("area", &json!({ "handle": h.hex() })).unwrap();
    assert_eq!((r["area"].as_f64(), r["perimeter"].as_f64()), (Some(100.0), Some(40.0)));
    assert_eq!(click(&s, 5.0, 5.0), Some(h));
    // Its last point on its first closes it: an island, as drawn.
    let again = [&CUP[..], &CUP[..1]].concat();
    let (mut s, h) = solid(vec![path(&RING, false), path(&again, true)], Vec::new());
    assert_eq!(s.execute("area", &json!({ "handle": h.hex() })).unwrap()["area"].as_f64(), Some(64.0));
    assert_eq!(click(&s, 5.0, 5.0), None);
}

/// A solid hatch with no closed path fills nothing: no area, and no object under a click inside
/// the shape. It is still found on its stored sides and by a window.
#[test]
fn a_solid_hatch_with_only_an_open_path_is_selected_by_its_sides() {
    let (mut s, h) = solid(vec![path(&CUP, true)], Vec::new());
    let e = s.execute("area", &json!({ "handle": h.hex() })).unwrap_err().to_string();
    assert!(e.contains("object has no area"), "{e}");
    assert_eq!(click(&s, 5.0, 5.0), None);
    assert_eq!(click(&s, 5.0, 2.0), Some(h), "on a stored side");
    assert_eq!(boxed(&s, (0.0, 0.0), (10.0, 10.0), false), [h], "window");
    assert_eq!(boxed(&s, (4.0, 1.0), (6.0, 3.0), true), [h], "crossing a stored side");
}

/// The side a path stored as open doesn't have is not there for a click, a crossing box, a fence
/// or an object snap.
#[test]
fn the_missing_side_of_an_open_path_is_not_found() {
    let snapped = |s: &Session, x: f64, y: f64| {
        let hit = osnap(s.doc().unwrap(), &Space::Model, Vec2::new(x, y), 0.5, mode::MID | mode::HATCH, None, false);
        hit.map(|hit| hit.point)
    };
    let fence = |s: &Session, x: f64| select_fence(s.doc().unwrap(), &Space::Model, &[Vec2::new(x - 0.5, 5.0), Vec2::new(x + 0.5, 5.0)]);
    for open in [false, true] {
        let (mut s, h) = solid(vec![path(&CUP, open)], Vec::new());
        change(&mut s, h, |x| (x.solid, x.pattern, x.scale) = (false, "ANSI31".into(), 1000.0));
        let there = if open { vec![] } else { vec![h] };
        assert_eq!(click(&s, 2.0, 5.0), there.first().copied(), "open: {open}");
        assert_eq!(boxed(&s, (1.5, 4.5), (2.5, 5.5), true), there, "open: {open}");
        assert_eq!(fence(&s, 2.0), there, "open: {open}");
        assert_eq!(snapped(&s, 2.0, 5.0), (!open).then_some(Vec2::new(2.0, 5.0)), "open: {open}");
        // The side across from it is.
        assert_eq!((click(&s, 8.0, 5.0), snapped(&s, 8.0, 5.0)), (Some(h), Some(Vec2::new(8.0, 5.0))), "open: {open}");
    }
}

/// A solid hatch whose only path is one of separate edges draws nothing and has no extents: a box
/// doesn't find it, Select All does.
#[test]
fn a_solid_hatch_of_separate_edges_only_is_found_by_select_all() {
    let edges = CUP.windows(2).map(|w| w.iter().map(|(x, y)| PolyVertex::new(Vec2::new(*x, *y))).collect()).collect();
    let (mut s, h) = solid(Vec::new(), vec![HatchOpenLoop { edges, polyline: None, boundary_flags: 33, sources: Vec::new() }]);
    assert!(s.execute("area", &json!({ "handle": h.hex() })).is_err());
    assert_eq!((click(&s, 5.0, 5.0), click(&s, 5.0, 2.0)), (None, None));
    for crossing in [false, true] {
        assert!(boxed(&s, (0.0, 0.0), (10.0, 10.0), crossing).is_empty(), "crossing: {crossing}");
    }
    s.execute("selectall", &json!({})).unwrap();
    assert!(s.state().unwrap().selection.contains(&h));
}

/// In place, the closed path is traced again from its scaled object; the open one goes along when
/// its own objects were scaled or, having none, when the whole closed boundary was.
#[test]
fn an_unequal_scale_in_place_takes_the_open_path_along() {
    for (line_too, linked, x) in [(true, true, 40.0), (false, true, 20.0), (false, false, 40.0)] {
        let (mut s, [square, line, h]) = drawing();
        if !linked {
            change(&mut s, h, |x| x.open_loops[0].sources.clear());
        }
        let mut handles = vec![square.hex(), h.hex()];
        if line_too {
            handles.push(line.hex());
        }
        s.execute("scale", &json!({ "handles": handles, "base": [0, 0], "x": 2, "y": 1 })).unwrap();
        let now = hatch(&s, h);
        assert!(now.associative && now.loops[0].vertices.iter().any(|v| v.p.x > 19.9), "the closed path followed");
        let l = &now.open_loops[0];
        assert_eq!(l.edges[0][0].p, Vec2::new(x, 0.0), "line scaled: {line_too}, linked: {linked}");
        let want: &[Handle] = if linked { &[line] } else { &[] };
        assert_eq!(l.sources, want, "line scaled: {line_too}, linked: {linked}");
    }
}

/// The same for a hatch whose only path is open, and the command doesn't say it left it out.
#[test]
fn an_unequal_scale_in_place_takes_a_hatch_of_open_paths_only_along() {
    let (mut s, [_, line, h]) = drawing();
    change(&mut s, h, |x| x.loops.clear());
    let r = s.execute("scale", &json!({ "handles": [line.hex(), h.hex()], "base": [0, 0], "x": 2, "y": 1 })).unwrap();
    assert_eq!(r["skipped"], json!([]));
    let x = hatch(&s, h);
    assert!(x.associative);
    assert_eq!((x.open_loops[0].edges[0][0].p, x.open_loops[0].sources.as_slice()), (Vec2::new(40.0, 0.0), &[line][..]));
}

/// The same for a copy, which is linked to the copied objects.
#[test]
fn an_unequal_scale_copy_takes_a_hatch_of_open_paths_only_along() {
    for with_line in [true, false] {
        let (mut s, [square, line, h]) = drawing();
        change(&mut s, h, |x| x.loops.clear());
        let other = if with_line { line } else { square };
        let args = json!({ "handles": [other.hex(), h.hex()], "base": [0, 0], "x": 2, "y": 1, "copy": true });
        let r = s.execute("scale", &args).unwrap();
        if !with_line {
            assert_eq!(r["skipped"], json!([h.hex()]), "its object isn't copied");
            continue;
        }
        assert_eq!(r["skipped"], json!([]));
        let x = copied(&s, h);
        assert!(x.associative);
        assert_eq!((x.open_loops[0].edges[0][0].p, x.open_loops[0].sources.as_slice()), (Vec2::new(40.0, 0.0), &[handle(&r["handles"][0])][..]));
    }
}

/// Typed, the hatches follow after the numbers are checked, so SCALE XY looks at their origins first.
#[test]
fn an_unequal_scale_keeps_the_pattern_origin_in_the_number_range() {
    for closed_path in [true, false] {
        let (mut s, [_, line, h]) = drawing();
        change(&mut s, h, |x| {
            x.origin = Vec2::new(1e308, 0.0);
            if !closed_path {
                x.loops.clear();
            }
        });
        for input in ["SCALE", "ALL", "", "0,0", "XY", "2", "1"] {
            let _ = s.cmdline(input);
        }
        s.cancel();
        assert_eq!(hatch(&s, h).origin, Vec2::new(1e308, 0.0), "closed path: {closed_path}");
        let EntityKind::Line(l) = &s.doc().unwrap().entity(line).unwrap().kind else { panic!() };
        assert_eq!(l.a.x, 20.0, "nothing was scaled");
    }
}

/// The end of a LISP routine compares with the drawing before it, across the SCALE XY it ran. (A path
/// with a corner: a straight one scaled by any two factors is also one turned and scaled evenly.)
#[test]
fn an_unequal_scale_in_a_lisp_routine_keeps_the_link() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let edit = "(progn (setq d (entget e)) (entmod (subst (list 10 18.0 0.0) (assoc 10 d) d)))";
    let scale = "(command \"_.SCALE\" \"_ALL\" \"\" \"0,0\" \"_XY\" 2 1)";
    let cases = [
        (scale.to_string(), 40.0, true),
        (format!("{scale} (command \"_.MOVE\" \"_ALL\" \"\" \"0,0\" \"5,0\") {scale}"), 90.0, true),
        (format!("{edit} {scale}"), 40.0, false),
        (format!("{scale} {edit}"), 40.0, false),
    ];
    for (code, x, linked) in cases {
        for programmatic in [false, true] {
            let (mut s, [.., h]) = drawing();
            let line = handle(&s.execute("pline", &json!({ "points": [[20, 0], [20, 10], [25, 10]] })).unwrap()["handle"]);
            change(&mut s, h, |x| {
                x.loops.clear();
                x.open_loops[0].edges.push(vec![PolyVertex::new(Vec2::new(20.0, 10.0)), PolyVertex::new(Vec2::new(25.0, 10.0))]);
                x.open_loops[0].sources = vec![line];
            });
            let code = format!("(progn (setq e (handent \"{}\")) {code} (princ))", line.hex());
            if programmatic {
                s.execute("lisp", &json!({ "code": code })).unwrap();
            } else {
                s.cmdline(&code).unwrap();
            }
            let now = hatch(&s, h);
            assert_eq!(now.open_loops[0].edges[0][0].p, Vec2::new(x, 0.0), "{code}");
            let want: &[Handle] = if linked { &[line] } else { &[] };
            assert_eq!(now.open_loops[0].sources, want, "programmatic {programmatic}: {code}");
            assert_eq!(now.associative, linked);
        }
    }
}

/// Picking an associative hatch picks the objects of its open paths too.
#[test]
fn picking_the_hatch_takes_the_objects_of_its_open_paths() {
    let (mut s, [square, line, h]) = drawing();
    s.settings.pickstyle = 2;
    change(&mut s, h, |x| (x.solid, x.pattern) = (true, "SOLID".into()));
    s.idle_click(Vec2::new(5.0, 5.0), false).unwrap();
    assert_eq!(s.selection(), [h, square, line]);
}

/// Four corners stored as open (group 73 = 0), without the point that would close them.
fn stored_open(s: &mut Session, h: Handle) {
    change(s, h, |x| x.loops[0].open = true);
}

/// A path stored as open is closed only when it is filled again from a changed boundary, not when
/// it goes along with it.
#[test]
fn a_path_stored_as_open_stays_open_when_it_goes_along_with_its_object() {
    let edits: [(&str, Value); 5] = [
        ("move", json!({ "from": [0, 0], "to": [3, 0] })),
        ("rotate", json!({ "base": [0, 0], "angle": 30 })),
        ("mirror", json!({ "p1": [0, 0], "p2": [1, 3], "erase": true })),
        ("scale", json!({ "base": [1, 1], "factor": 2 })),
        ("scale", json!({ "base": [1, 1], "x": 2, "y": 3 })),
    ];
    for (command, args) in edits {
        let (mut s, [square, line, h]) = drawing();
        stored_open(&mut s, h);
        let was = hatch(&s, h).loops[0].vertices.clone();
        let mut args = args.clone();
        args["handles"] = json!([square.hex(), line.hex(), h.hex()]);
        s.execute(command, &args).unwrap();
        let x = hatch(&s, h);
        assert!(x.loops[0].open, "{command} {args}");
        assert!(x.associative && x.loops[0].sources == [square], "{command} {args}");
        let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(square).unwrap().kind else { panic!() };
        assert_ne!(x.loops[0].vertices, was);
        let on = |v: &PolyVertex| p.vertices.iter().any(|w| w.p.near(v.p, 1e-9));
        assert!(x.loops[0].vertices.len() == 4 && x.loops[0].vertices.iter().all(on), "{command} {args}");
    }
    // One corner moved: filled again, and closed as the polyline is.
    let (mut s, [.., h]) = drawing();
    stored_open(&mut s, h);
    s.execute("stretch", &json!({ "window": [[9, 9], [11, 11]], "delta": [5, 5] })).unwrap();
    let l = &hatch(&s, h).loops[0];
    assert!(!l.open && l.vertices.iter().any(|v| v.p.near(Vec2::new(15.0, 15.0), 1e-9)), "{l:?}");
}

#[test]
fn a_scale_xy_copy_of_a_path_stored_as_open_stays_open() {
    for (x, y) in [(2, 2), (2, 3)] {
        let (mut s, [square, line, h]) = drawing();
        stored_open(&mut s, h);
        s.execute("scale", &json!({ "handles": [square.hex(), line.hex(), h.hex()], "base": [0, 0], "x": x, "y": y, "copy": true })).unwrap();
        let c = copied(&s, h);
        assert!(c.loops[0].open && c.associative, "{x}, {y}");
        assert!(c.loops[0].vertices.iter().any(|v| v.p.near(Vec2::new(20.0, 10.0 * f64::from(y)), 1e-9)), "{x}, {y}: {:?}", c.loops[0].vertices);
    }
}

/// A closed boundary added to a hatch takes the place of a path with the same corners stored as
/// open, which may enclose nothing; one the hatch already has isn't lost to such a path.
#[test]
fn hatchedit_lets_a_closed_boundary_replace_the_same_path_stored_as_open() {
    let (mut s, [square, _, h]) = drawing();
    stored_open(&mut s, h);
    s.execute("hatchedit", &json!({ "handles": [h.hex()], "addBoundary": [square.hex()] })).unwrap();
    let x = hatch(&s, h);
    assert_eq!((x.loops.len(), x.loops[0].open), (1, false));

    let (mut s, [_, _, h]) = drawing();
    change(&mut s, h, |x| {
        let mut open = x.loops[0].clone();
        open.open = true;
        x.loops.insert(0, open);
    });
    let other = handle(&s.execute("rectang", &json!({ "p1": [40, 0], "p2": [50, 10] })).unwrap()["handle"]);
    s.execute("hatchedit", &json!({ "handles": [h.hex()], "addBoundary": [other.hex()] })).unwrap();
    let x = hatch(&s, h);
    assert_eq!(x.loops.iter().map(|l| l.open).collect::<Vec<_>>(), [false, false]);
}

/// The hatches of a drawing, in its blocks too, each with the objects its open path names (`None`
/// for a handle no object beside it has).
fn linked_lines(d: &cadcraft_engine::doc::Drawing) -> Vec<Vec<Option<f64>>> {
    let mut out = Vec::new();
    for st in std::iter::once(&d.model).chain(d.blocks.values().map(|b| &b.entities)) {
        for e in st.iter() {
            let EntityKind::Hatch(h) = &e.kind else { continue };
            let length = |s: &Handle| match &st.get(*s)?.kind {
                EntityKind::Line(l) => Some((l.b - l.a).len()),
                _ => Some(-1.0),
            };
            out.push(h.open_loops[0].sources.iter().map(length).collect());
        }
    }
    out
}

/// Where objects get new handles, an open path is linked to the copy of its object or to nothing,
/// never to whatever has the old handle there.
#[test]
fn an_open_path_in_another_drawing_names_no_other_object() {
    crate::refedit_xref::hooks();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hatch-open-paths-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let (mut s, [square, line, h]) = drawing();
    // A closed path would take the links with it where it loses its own.
    change(&mut s, h, |x| x.loops.clear());
    let mut wrong = Vec::new();
    let mut check = |route: &str, links: Vec<Vec<Option<f64>>>, want: &[Option<f64>]| {
        if links.is_empty() || links.iter().any(|l| l != want) {
            wrong.push(format!("{route}: {links:?}"));
        }
    };
    let file = path("source.dxf");
    std::fs::write(&file, cadcraft_io::write(s.doc().unwrap(), "source.dxf").unwrap()).unwrap();
    // Its line, 10 long, has the second handle; written first, it gets the first one.
    s.execute("wblock", &json!({ "path": path("w.dxf"), "handles": [line.hex(), square.hex(), h.hex()] })).unwrap();
    let written = |name: &str| cadcraft_io::read(&std::fs::read(path(name)).unwrap(), name).unwrap();
    check("wblock", linked_lines(&written("w.dxf")), &[Some(10.0)]);

    s.execute("copyclip", &json!({ "handles": [line.hex(), square.hex(), h.hex()] })).unwrap();
    s.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "other", None);
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    check("pasteclip", linked_lines(s.doc().unwrap()), &[]);

    for command in ["import", "insert", "xattach"] {
        // Its first objects have the handles of the file's.
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
        s.execute(command, &json!({ "path": file, "file": file, "name": "SRC", "at": [100, 0] })).unwrap();
        check(command, linked_lines(s.doc().unwrap()), if command == "xattach" { &[Some(10.0)] } else { &[] });
        if command == "xattach" {
            let r = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
            s.execute("refedit", &json!({ "handle": r.hex() })).unwrap();
            s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
            s.execute("refclose", &json!({ "option": "save" })).unwrap();
            // The edit itself ends the link.
            check("refclose", linked_lines(&written("source.dxf")), &[]);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A path stored as open that repeats its first point has the corners of the closed boundary: the
/// boundary isn't added a second time, which would empty the fill, nor drawn with a corner twice.
#[test]
fn hatchedit_knows_a_circle_stored_as_open_by_its_repeated_point() {
    let circle = || {
        let mut s = Session::new();
        let c = handle(&s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap()["handle"]);
        let h = handle(&s.execute("hatch", &json!({ "handles": [c.hex()] })).unwrap()["handle"]);
        change(&mut s, h, |x| {
            let first = x.loops[0].vertices[0];
            x.loops[0].vertices.push(PolyVertex::new(first.p));
            x.loops[0].open = true;
        });
        let n = hatch(&s, h).loops[0].vertices.len();
        (s, c, h, n)
    };
    let (mut s, c, h, _) = circle();
    s.execute("hatchedit", &json!({ "handles": [h.hex()], "addBoundary": [c.hex()] })).unwrap();
    assert_eq!(hatch(&s, h).loops.len(), 1);

    let (mut s, _, h, n) = circle();
    let made = s.execute("hatchedit", &json!({ "handles": [h.hex()], "recreate": true })).unwrap();
    let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(handle(&made["handles"][0])).unwrap().kind else { panic!("{made}") };
    assert_eq!((p.closed, p.vertices.len()), (true, n - 1));
}
