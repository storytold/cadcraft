//! Associative hatches follow their boundary objects (#451): MOVE, STRETCH and SCALE of a
//! boundary fill the hatch again; erasing an island lets the hatch fill it; erasing or opening
//! the outer boundary, or moving the hatch on its own, ends the link.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Circle, ClipBoundary, Entity, EntityKind, Handle, Hatch, HatchLoop, Insert, Line, LwPolyline, RayLine, Solid};
use cadcraft_engine::geom::{Bounds2, PolyVertex, Polyline, Vec2, Vec3, shoelace};
use serde_json::{Value, json};
use std::sync::Arc;

fn hatch(s: &Session, h: &str) -> Hatch {
    let h = Handle::parse_hex(h).unwrap();
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Hatch(x) => x.clone(),
        k => panic!("not a hatch: {k:?}"),
    }
}

fn outline(l: &HatchLoop) -> Vec<Vec2> {
    Polyline { vertices: l.vertices.clone(), closed: true }.tessellate(1e-4)
}

/// Filled area: outer loops minus islands.
fn area(h: &Hatch) -> f64 {
    h.loops.iter().map(|l| shoelace(&outline(l)).abs() * if l.outer { 1.0 } else { -1.0 }).sum()
}

fn bounds(h: &Hatch) -> Bounds2 {
    Bounds2::from_points(h.loops.iter().flat_map(outline))
}

fn handle(v: &Value) -> String {
    v["handle"].as_str().unwrap().to_string()
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> String {
    s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

/// A 10 x 10 square of four separate lines, hatched by picking inside.
fn square_of_lines(s: &mut Session) -> (Vec<String>, String) {
    let ls = vec![
        line(s, [0.0, 0.0], [10.0, 0.0]),
        line(s, [10.0, 0.0], [10.0, 10.0]),
        line(s, [10.0, 10.0], [0.0, 10.0]),
        line(s, [0.0, 10.0], [0.0, 0.0]),
    ];
    let h = handle(&s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap());
    (ls, h)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6 * (1.0 + b.abs())
}

#[test]
fn pick_point_hatch_follows_stretched_lines() {
    let mut s = Session::new();
    let (ls, h) = square_of_lines(&mut s);
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    let mut src: Vec<String> = hh.loops[0].sources.iter().map(|h| h.hex()).collect();
    src.sort();
    let mut want = ls.clone();
    want.sort();
    assert_eq!(src, want, "the outer loop remembers its four lines");
    // Stretch the right edge 5 units to the right: the hatch fills 15 x 10.
    s.execute("stretch", &json!({ "window": [[8, -1], [12, 11]], "delta": [5, 0] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert!(close(area(&hh), 150.0), "area {}", area(&hh));
    // Undo puts the hatch back with its boundary.
    s.execute("u", &json!({})).unwrap();
    assert!(close(area(&hatch(&s, &h)), 100.0));
}

#[test]
fn hatch_of_selected_polyline_follows_move_and_scale() {
    let mut s = Session::new();
    let r = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [4, 2] })).unwrap());
    let h = handle(&s.execute("hatch", &json!({ "handles": [r.clone()] })).unwrap());
    s.execute("move", &json!({ "handles": [r.clone()], "delta": [100, 50] })).unwrap();
    let b = bounds(&hatch(&s, &h));
    assert!(b.min.dist(Vec2::new(100.0, 50.0)) < 1e-9 && b.max.dist(Vec2::new(104.0, 52.0)) < 1e-9, "{b:?}");
    s.execute("scale", &json!({ "handles": [r], "base": [100, 50], "factor": 2 })).unwrap();
    let hh = hatch(&s, &h);
    assert!(close(area(&hh), 32.0), "area {}", area(&hh));
    assert!(hh.associative);
}

#[test]
fn moving_hatch_with_its_boundary_keeps_the_link() {
    let mut s = Session::new();
    let (mut ls, h) = square_of_lines(&mut s);
    ls.push(h.clone());
    s.execute("move", &json!({ "handles": ls, "delta": [20, 0] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert!(close(area(&hh), 100.0));
    assert!(bounds(&hh).min.dist(Vec2::new(20.0, 0.0)) < 1e-6);
}

#[test]
fn erased_island_is_filled_erased_boundary_ends_the_link() {
    let mut s = Session::new();
    let r = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap());
    let c = handle(&s.execute("circle", &json!({ "center": [10, 10], "radius": 2 })).unwrap());
    let h = handle(&s.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap());
    assert_eq!(hatch(&s, &h).loops.len(), 2, "outer + circle island");
    s.execute("erase", &json!({ "handles": [c] })).unwrap();
    let hh = hatch(&s, &h);
    assert_eq!(hh.loops.len(), 1, "the island's area is hatched");
    assert!(hh.associative);
    assert!(close(area(&hh), 400.0));
    // Erasing the outer boundary keeps the hatch where it is, no longer associative.
    s.execute("erase", &json!({ "handles": [r] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(!hh.associative);
    assert!(hh.loops.iter().all(|l| l.sources.is_empty()));
    assert!(close(area(&hh), 400.0));
    assert!(s.log.iter().any(|m| m.contains("no longer associative")), "{:?}", s.log);
}

#[test]
fn a_boundary_erased_from_the_command_line_by_lisp_detaches_its_hatch() {
    let mut session = Session::new();
    let boundary = handle(&session.execute("rectang", &json!({ "p1": [0, 0], "p2": [4, 2] })).unwrap());
    let hatch_handle = handle(&session.execute("hatch", &json!({ "handles": [&boundary], "associative": true })).unwrap());
    let before = hatch(&session, &hatch_handle);
    assert!(before.associative);
    assert_eq!(before.loops[0].sources.len(), 1);

    session.cmdline(&format!(r#"(entdel (handent "{boundary}"))"#)).unwrap();

    assert!(session.doc().unwrap().entity(Handle::parse_hex(&boundary).unwrap()).is_none());
    let after = hatch(&session, &hatch_handle);
    assert!(!after.associative);
    assert!(after.loops.iter().all(|loop_| loop_.sources.is_empty()));
    assert!(close(area(&after), area(&before)));

    session.execute("u", &json!({})).unwrap();
    assert!(session.doc().unwrap().entity(Handle::parse_hex(&boundary).unwrap()).is_some());
    assert_eq!(hatch(&session, &hatch_handle), before);
}

#[test]
fn restoring_the_boundary_in_the_same_lisp_expression_keeps_the_hatch_link() {
    let mut session = Session::new();
    let boundary = handle(&session.execute("rectang", &json!({ "p1": [0, 0], "p2": [4, 2] })).unwrap());
    let hatch_handle = handle(&session.execute("hatch", &json!({ "handles": [&boundary], "associative": true })).unwrap());
    let before = hatch(&session, &hatch_handle);

    session.cmdline(&format!(r#"(progn (setq boundary (handent "{boundary}")) (entdel boundary) (entdel boundary))"#)).unwrap();

    assert_eq!(hatch(&session, &hatch_handle), before);
}

#[test]
fn a_new_hatch_loses_the_link_to_a_boundary_erased_in_the_same_expression() {
    let mut session = Session::new();
    session
        .cmdline(
            r#"(progn
        (setvar "HPASSOC" 1)
        (command "_.PLINE" '(0 0) '(4 0) '(4 2) '(0 2) "_Close")
        (setq boundary (entlast))
        (command "_.HATCH" "_u" "45" 1 "_n" boundary "")
        (entdel boundary))"#,
        )
        .unwrap();
    let drawing = session.doc().unwrap();
    assert_eq!(drawing.model.len(), 1);
    let EntityKind::Hatch(created) = &drawing.model.iter().next().unwrap().kind else { panic!("expected the hatch") };
    assert!(!created.associative);
    assert!(created.loops.iter().all(|loop_| loop_.sources.is_empty()));
    assert!(close(area(created), 8.0));
}

#[test]
fn a_new_hatch_fills_an_island_erased_in_the_same_lisp_expression() {
    let create = r#"
        (setvar "HPASSOC" 1)
        (command "_.PLINE" '(0 0) '(6 0) '(6 6) '(0 6) "_Close")
        (setq outer (entlast))
        (command "_.PLINE" '(2 2) '(4 2) '(4 4) '(2 4) "_Close")
        (setq island (entlast))
        (command "_.HATCH" "_u" "45" 1 "_n" (ssadd island (ssadd outer)) "")"#;
    let mut intact = Session::new();
    intact.cmdline(&format!("(progn {create})")).unwrap();
    let drawing = intact.doc().unwrap();
    let intact_hatch = drawing
        .model
        .iter()
        .find_map(|entity| match &entity.kind {
            EntityKind::Hatch(hatch) => Some(hatch),
            _ => None,
        })
        .unwrap();
    assert_eq!(intact_hatch.loops.len(), 2, "the nested boundary is an island");
    assert!(intact_hatch.associative);

    let mut session = Session::new();
    session.cmdline(&format!("(progn {create} (entdel island))")).unwrap();
    let drawing = session.doc().unwrap();
    assert_eq!(drawing.model.len(), 2, "the outer boundary and the hatch remain");
    let outer = drawing.model.iter().find(|entity| !matches!(entity.kind, EntityKind::Hatch(_))).unwrap();
    let filled = drawing
        .model
        .iter()
        .find_map(|entity| match &entity.kind {
            EntityKind::Hatch(hatch) => Some(hatch),
            _ => None,
        })
        .unwrap();
    assert!(filled.associative, "the outer boundary keeps its association");
    assert_eq!(filled.loops.len(), 1, "the erased island now fills");
    assert_eq!(filled.loops[0].sources, [outer.handle]);
    assert!(close(area(filled), 36.0));
}

#[test]
fn opening_the_boundary_ends_the_link() {
    let mut s = Session::new();
    let (ls, h) = square_of_lines(&mut s);
    // Pull the top edge away: the lines no longer enclose an area.
    s.execute("move", &json!({ "handles": [ls[2].clone()], "delta": [0, 5] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(!hh.associative);
    assert!(close(area(&hh), 100.0), "the hatch keeps its shape");
}

#[test]
fn moving_or_copying_the_hatch_alone_ends_the_link() {
    let mut s = Session::new();
    let (_, h) = square_of_lines(&mut s);
    let n = s.doc().unwrap().model.len();
    s.execute("copy", &json!({ "handles": [h.clone()], "delta": [30, 0] })).unwrap();
    let copy = s.doc().unwrap().model.iter().skip(n).find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle.hex()).unwrap();
    assert!(!hatch(&s, &copy).associative, "a copy away from the boundary isn't associative");
    assert!(hatch(&s, &h).associative, "the original still is");
    s.execute("move", &json!({ "handles": [h.clone()], "delta": [0, 30] })).unwrap();
    assert!(!hatch(&s, &h).associative);
}

/// The handles a command returned, in order.
fn handles(v: &Value) -> Vec<String> {
    v["handles"].as_array().unwrap().iter().map(|h| h.as_str().unwrap().to_string()).collect()
}

fn sorted_sources(h: &Hatch) -> Vec<String> {
    let mut v: Vec<String> = h.loops.iter().flat_map(|l| &l.sources).map(|h| h.hex()).collect();
    v.sort();
    v
}

#[test]
fn copying_the_hatch_with_its_boundary_keeps_the_copy_associative() {
    let mut s = Session::new();
    let (mut ls, h) = square_of_lines(&mut s);
    ls.push(h.clone());
    let out = handles(&s.execute("copy", &json!({ "handles": ls, "delta": [30, 0] })).unwrap());
    assert_eq!(out.len(), 5);
    let (copied_lines, copy) = (out[..4].to_vec(), out[4].clone());
    let ch = hatch(&s, &copy);
    assert!(ch.associative, "the copy follows its own boundary");
    let mut want = copied_lines.clone();
    want.sort();
    assert_eq!(sorted_sources(&ch), want, "the copy's loop names the copied lines");
    assert!(bounds(&ch).min.dist(Vec2::new(30.0, 0.0)) < 1e-6);
    // Stretch the copied right edge out by 5: the copy fills 15 x 10, the original stays 10 x 10.
    s.execute("stretch", &json!({ "window": [[38, -1], [42, 11]], "delta": [5, 0] })).unwrap();
    let ch = hatch(&s, &copy);
    assert!(ch.associative);
    assert!(close(area(&ch), 150.0), "copy area {}", area(&ch));
    let oh = hatch(&s, &h);
    assert!(oh.associative);
    assert!(close(area(&oh), 100.0), "original area {}", area(&oh));
}

#[test]
fn copying_the_hatch_with_part_of_its_boundary_ends_the_copys_link() {
    let mut s = Session::new();
    let (ls, h) = square_of_lines(&mut s);
    let sel = vec![ls[0].clone(), ls[1].clone(), ls[2].clone(), h.clone()];
    let out = handles(&s.execute("copy", &json!({ "handles": sel, "delta": [30, 0] })).unwrap());
    let ch = hatch(&s, &out[3]);
    assert!(!ch.associative, "three of four lines don't enclose the copy");
    assert!(hatch(&s, &h).associative);
}

#[test]
fn mirroring_the_hatch_onto_itself_with_part_of_its_boundary_ends_the_copys_link() {
    let mut s = Session::new();
    let (ls, h) = square_of_lines(&mut s);
    let sel = vec![ls[0].clone(), ls[1].clone(), ls[2].clone(), h.clone()];
    let out = handles(&s.execute("mirror", &json!({ "handles": sel, "p1": [5, 0], "p2": [5, 10] })).unwrap());
    let ch = hatch(&s, &out[3]);
    assert!(!ch.associative, "a copy made with part of its boundary keeps no link, even where the original boundary still encloses it");
    assert!(sorted_sources(&ch).is_empty());
    assert!(hatch(&s, &h).associative);
}

#[test]
fn copying_a_selection_that_names_an_object_twice_copies_it_once() {
    let mut s = Session::new();
    let (mut ls, h) = square_of_lines(&mut s);
    ls.push(h);
    let twice: Vec<String> = ls.iter().chain(ls.iter()).cloned().collect();
    let out = handles(&s.execute("copy", &json!({ "handles": twice, "delta": [30, 0] })).unwrap());
    assert_eq!(out.len(), 5, "one copy per object");
    let ch = hatch(&s, &out[4]);
    assert!(ch.associative);
    let mut want = out[..4].to_vec();
    want.sort();
    assert_eq!(sorted_sources(&ch), want);
}

#[test]
fn copying_the_hatch_with_its_boundary_twice_links_each_copy_to_its_own_lines() {
    let mut s = Session::new();
    let (mut ls, h) = square_of_lines(&mut s);
    ls.push(h);
    let out = handles(&s.execute("copy", &json!({ "handles": ls, "delta": [30, 0], "count": 2 })).unwrap());
    assert_eq!(out.len(), 10);
    for set in out.chunks(5) {
        let ch = hatch(&s, &set[4]);
        assert!(ch.associative);
        let mut want = set[..4].to_vec();
        want.sort();
        assert_eq!(sorted_sources(&ch), want);
    }
}

#[test]
fn mirroring_the_hatch_with_its_boundary_keeps_the_copy_associative() {
    let mut s = Session::new();
    let (mut ls, h) = square_of_lines(&mut s);
    ls.push(h.clone());
    let out = handles(&s.execute("mirror", &json!({ "handles": ls, "p1": [20, 0], "p2": [20, 10] })).unwrap());
    let ch = hatch(&s, &out[4]);
    assert!(ch.associative, "the mirrored copy follows its own boundary");
    let mut want = out[..4].to_vec();
    want.sort();
    assert_eq!(sorted_sources(&ch), want);
    assert!(bounds(&ch).min.dist(Vec2::new(30.0, 0.0)) < 1e-6);
    assert!(hatch(&s, &h).associative);
}

/// ROTATE and SCALE with the copy option copy a hatch together with its boundary; the copy names
/// the copied lines and the original keeps its own.
fn assert_copy_follows_copied_lines(s: &Session, out: &[String], original: &str) {
    assert_eq!(out.len(), 5);
    let ch = hatch(s, &out[4]);
    assert!(ch.associative, "the copy follows its own boundary");
    let mut want = out[..4].to_vec();
    want.sort();
    assert_eq!(sorted_sources(&ch), want, "the copy's loop names the copied lines");
    assert!(hatch(s, original).associative);
}

#[test]
fn rotating_a_copy_of_the_hatch_with_its_boundary_keeps_the_copy_associative() {
    let mut s = Session::new();
    let (mut ls, h) = square_of_lines(&mut s);
    ls.push(h.clone());
    let out = handles(&s.execute("rotate", &json!({ "handles": ls, "base": [20, 0], "angle": 90, "copy": true })).unwrap());
    assert_copy_follows_copied_lines(&s, &out, &h);
    assert!(close(area(&hatch(&s, &out[4])), 100.0));
}

#[test]
fn scaling_a_copy_of_the_hatch_with_its_boundary_keeps_the_copy_associative() {
    let mut s = Session::new();
    let (mut ls, h) = square_of_lines(&mut s);
    ls.push(h.clone());
    let out = handles(&s.execute("scale", &json!({ "handles": ls, "base": [30, 0], "factor": 2, "copy": true })).unwrap());
    assert_copy_follows_copied_lines(&s, &out, &h);
    assert!(close(area(&hatch(&s, &out[4])), 400.0));
    assert!(close(area(&hatch(&s, &h)), 100.0));
}

#[test]
fn imported_boundary_flags_survive_refill_and_copy() {
    let mut session = Session::new();
    let boundary = handle(&session.execute("rectang", &json!({ "p1": [0, 0], "p2": [4, 2] })).unwrap());
    let hatch_handle = handle(&session.execute("hatch", &json!({ "handles": [boundary.clone()] })).unwrap());
    session.doc_mut().unwrap().model.modify(Handle::parse_hex(&hatch_handle).unwrap(), |entity| {
        if let EntityKind::Hatch(hatch) = &mut entity.kind {
            hatch.loops[0].boundary_flags = Some(7);
        }
    });
    let expected = hatch(&session, &hatch_handle).loops[0].boundary_flags;
    session.execute("move", &json!({ "handles": [boundary], "delta": [10, 0] })).unwrap();
    assert_eq!(hatch(&session, &hatch_handle).loops[0].boundary_flags, expected);
    let count = session.doc().unwrap().model.len();
    session.execute("copy", &json!({ "handles": [hatch_handle], "delta": [30, 0] })).unwrap();
    let copy = session.doc().unwrap().model.iter().skip(count).find(|entity| matches!(entity.kind, EntityKind::Hatch(_))).unwrap();
    let EntityKind::Hatch(copied) = &copy.kind else { panic!("not a hatch") };
    assert_eq!(copied.loops[0].boundary_flags, expected);
}

/// Removing the outer loop through HATCHEDIT re-nests the island into the outer loop, and
/// the stored External (1) bit follows: the island's flags go from 6 (bit clear) to 7.
#[test]
fn hatchedit_keeps_the_stored_external_bit_in_step_when_the_outer_loop_goes() {
    let mut session = Session::new();
    let outer = handle(&session.execute("rectang", &json!({ "p1": [0, 0], "p2": [4, 4] })).unwrap());
    let inner = handle(&session.execute("rectang", &json!({ "p1": [1, 1], "p2": [3, 3] })).unwrap());
    let hatch_handle = handle(&session.execute("hatch", &json!({ "handles": [outer, inner], "associative": false })).unwrap());
    session.doc_mut().unwrap().model.modify(Handle::parse_hex(&hatch_handle).unwrap(), |entity| {
        if let EntityKind::Hatch(hatch) = &mut entity.kind {
            for l in &mut hatch.loops {
                l.boundary_flags = Some(if l.outer { 7 } else { 6 });
            }
        }
    });
    let outer_index = hatch(&session, &hatch_handle).loops.iter().position(|l| l.outer).expect("an outer loop");
    session.execute("hatchedit", &json!({ "handles": [hatch_handle.clone()], "removeLoops": [outer_index] })).unwrap();
    let loops = &hatch(&session, &hatch_handle).loops;
    assert_eq!(loops.len(), 1);
    assert!(loops[0].outer, "the island becomes the outer loop");
    assert_eq!(loops[0].boundary_flags, Some(7), "its stored External bit follows the new nesting");
}

#[test]
fn non_associative_hatch_keeps_no_sources() {
    let mut s = Session::new();
    let r = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [4, 2] })).unwrap());
    let h = handle(&s.execute("hatch", &json!({ "handles": [r.clone()], "associative": false })).unwrap());
    assert!(hatch(&s, &h).loops.iter().all(|l| l.sources.is_empty()));
    s.execute("move", &json!({ "handles": [r], "delta": [10, 0] })).unwrap();
    assert!(bounds(&hatch(&s, &h)).min.dist(Vec2::ZERO) < 1e-9, "stays put");
}

#[test]
fn hostile_sources_never_panic() {
    let mut s = Session::new();
    let r = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [4, 2] })).unwrap());
    let rh = Handle::parse_hex(&r).unwrap();
    let sq = vec![PolyVertex::new(Vec2::ZERO), PolyVertex::new(Vec2::new(4.0, 0.0)), PolyVertex::new(Vec2::new(4.0, 2.0))];
    let nan = vec![PolyVertex::new(Vec2::new(f64::NAN, 0.0)); 3];
    let mut sources = vec![Handle(u64::MAX), Handle(0), rh];
    sources.extend((1..10_000).map(Handle));
    let k = EntityKind::Hatch(Hatch {
        pattern: "ANSI31".into(),
        solid: false,
        loops: vec![
            HatchLoop { vertices: sq, outer: true, boundary_flags: None, sources: sources.clone() },
            HatchLoop { vertices: nan, outer: false, boundary_flags: None, sources },
        ],
        scale: 1.0,
        angle: 0.0,
        associative: true,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: Vec::new(),
        pixel_size: None,
    });
    s.add_entity(k).unwrap();
    s.execute("move", &json!({ "handles": [r], "delta": [1, 1] })).unwrap();
    s.execute("erase", &json!({ "handles": "all" })).ok();
}

#[test]
fn interactive_stretch_at_the_command_line_refills() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap());
    // Crossing-select the right edge and stretch it 5 to the right: the hatch fills 15 x 10.
    s.script("STRETCH\nC\n12,-1\n8,11\n\n0,0\n5,0\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert!(close(area(&hh), 150.0), "area {}", area(&hh));
}

/// A 20 x 20 square with a 4 x 4 square hole as a region, made by BOUNDARY from two rectangles
/// that stay in the drawing. Returns the outer rectangle, the inner one and the region.
fn square_with_hole_region(s: &mut Session) -> (String, String, String) {
    let a = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap());
    let b = handle(&s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap());
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let d = s.doc().unwrap();
    let r = d.model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle.hex();
    (a, b, r)
}

#[test]
fn hatch_over_a_region_and_its_objects_stays_associative() {
    let mut s = Session::new();
    let (_, b, _) = square_with_hole_region(&mut s);
    let h = handle(&s.execute("hatch", &json!({ "points": [[2, 2]] })).unwrap());
    let hh = hatch(&s, &h);
    assert!(hh.associative, "the new hatch keeps its link");
    assert!(hh.loops.iter().all(|l| !l.sources.is_empty()), "every loop remembers its objects");
    let before = area(&hh);
    // Grow the inner rectangle: the hole follows it and the filled area shrinks.
    s.execute("scale", &json!({ "handles": [b], "base": [10, 10], "factor": 1.5 })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert!(area(&hh) < before, "area {} was {before}", area(&hh));
}

#[test]
fn hatch_over_a_region_alone_follows_it() {
    let mut s = Session::new();
    let (a, b, r) = square_with_hole_region(&mut s);
    s.execute("erase", &json!({ "handles": [a, b] })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[2, 2]] })).unwrap());
    let hh = hatch(&s, &h);
    assert!(hh.associative, "the new hatch keeps its link");
    assert!(hh.loops.iter().any(|l| !l.outer), "the region's hole is an island");
    let (area0, b0) = (area(&hh), bounds(&hh));
    s.execute("move", &json!({ "handles": [r], "delta": [100, 50] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert!(close(area(&hh), area0), "the hole moved along: area {} was {area0}", area(&hh));
    assert!(bounds(&hh).min.x > b0.max.x, "the hatch moved with the region");
}

#[test]
fn hatch_over_a_rotated_region_keeps_its_hole() {
    // A hole off-centre: a half turn puts it where the outer loop was closest by bounds.
    let mut s = Session::new();
    let a = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap());
    let b = handle(&s.execute("rectang", &json!({ "p1": [1, 1], "p2": [3, 3] })).unwrap());
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 10 10) \"\")").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let r = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle.hex();
    s.execute("erase", &json!({ "handles": [a, b] })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[10, 10]] })).unwrap());
    let area0 = area(&hatch(&s, &h));
    s.execute("rotate", &json!({ "handles": [r], "base": [10, 10], "angle": 180 })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert!(close(area(&hh), area0), "the hole turned with the region: area {} was {area0}", area(&hh));
    let hole = hh.loops.iter().find(|l| !l.outer).expect("the hole stays");
    assert!(Bounds2::from_points(outline(hole)).min.x > 10.0, "the hole is where the region's hole went");
}

#[test]
fn moving_or_rotating_holed_region_with_its_hatch_keeps_hole() {
    let mut s = Session::new();
    let a = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap());
    let b = handle(&s.execute("rectang", &json!({ "p1": [1, 1], "p2": [5, 5] })).unwrap());
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 10 10) \"\")").unwrap();
    let r = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle.hex();
    s.execute("erase", &json!({ "handles": [a, b] })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[10, 10]] })).unwrap());

    s.execute("move", &json!({ "handles": [r.clone(), h.clone()], "delta": [100, 0] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert_eq!(hh.loops.len(), 2);
    assert!(close(area(&hh), 384.0), "area {}", area(&hh));
    let hole = hh.loops.iter().find(|l| !l.outer).expect("hole stays");
    assert!(Bounds2::from_points(outline(hole)).min.dist(Vec2::new(101.0, 1.0)) < 1e-6);

    s.execute("move", &json!({ "handles": [r.clone(), h.clone()], "delta": [-100, 0] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert_eq!(hh.loops.len(), 2);
    assert!(close(area(&hh), 384.0), "area {}", area(&hh));
    let hole = hh.loops.iter().find(|l| !l.outer).expect("hole stays");
    assert!(Bounds2::from_points(outline(hole)).min.dist(Vec2::new(1.0, 1.0)) < 1e-6);

    s.execute("rotate", &json!({ "handles": [r, h.clone()], "base": [50, 50], "angle": 180 })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert_eq!(hh.loops.len(), 2);
    assert!(close(area(&hh), 384.0), "area {}", area(&hh));
}

#[test]
fn union_filling_region_hole_drops_hatch_island() {
    let mut s = Session::new();
    let (a, b, r) = square_with_hole_region(&mut s);
    s.execute("erase", &json!({ "handles": [a, b] })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[2, 2]] })).unwrap());
    assert_eq!(hatch(&s, &h).loops.len(), 2);

    let c = handle(&s.execute("circle", &json!({ "center": [10, 10], "radius": 4 })).unwrap());
    s.execute("region", &json!({ "handles": [c.clone()] })).unwrap();
    s.execute("union", &json!({ "handles": [r, c] })).unwrap();

    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert_eq!(hh.loops.len(), 1, "filled hole is dropped: {:?}", hh.loops);
    assert!(hh.loops[0].outer);
    assert!(close(area(&hh), 400.0), "area {}", area(&hh));
}

#[test]
fn thin_walled_region_hatch_keeps_its_hole_on_move() {
    let mut s = Session::new();
    let a = handle(&s.execute("rectang", &json!({ "p1": [0, 0], "p2": [1000, 1000] })).unwrap());
    let b = handle(&s.execute("rectang", &json!({ "p1": [0.05, 0.05], "p2": [999.95, 999.95] })).unwrap());
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 0.025 500) \"\")").unwrap();
    let r = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle.hex();
    s.execute("erase", &json!({ "handles": [a, b] })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[0.025, 500]] })).unwrap());
    let expected = 1000.0 * 1000.0 - 999.9 * 999.9;
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert_eq!(hh.loops.len(), 2);
    assert!(close(area(&hh), expected), "area {}", area(&hh));

    s.execute("move", &json!({ "handles": [r], "delta": [10, 0] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative);
    assert_eq!(hh.loops.len(), 2);
    let outer = hh.loops.iter().find(|l| l.outer).unwrap();
    let island = hh.loops.iter().find(|l| !l.outer).unwrap();
    assert!(close(shoelace(&outline(outer)).abs(), 1_000_000.0));
    assert!(close(shoelace(&outline(island)).abs(), 999.9 * 999.9));
    assert!(close(area(&hh), expected), "area {}", area(&hh));
}

/// #4635: the hatch on a copied layout is filled from the boundary on the copy, not from the one
/// it was copied with.
#[test]
fn a_hatch_on_a_copied_layout_follows_the_boundary_there() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let outer = handle(&s.execute("rectang", &json!({ "p1": [20, 20], "p2": [60, 40] })).unwrap());
    s.execute("circle", &json!({ "center": [30, 30], "radius": 5 })).unwrap();
    let h = handle(&s.execute("hatch", &json!({ "points": [[50, 30]] })).unwrap());
    let original = hatch(&s, &h);
    assert_eq!(original.loops.len(), 2, "an outline and an island");
    s.execute("layout.copy", &json!({ "from": "Layout1", "to": "Copy" })).unwrap();
    let find = |s: &Session, want: fn(&EntityKind) -> bool| {
        let d = s.doc().unwrap();
        d.layout("Copy").unwrap().entities.iter().find(|e| want(&e.kind)).unwrap().handle.hex()
    };
    let copy = find(&s, |k| matches!(k, EntityKind::Hatch(_)));
    let copied_outer = find(&s, |k| matches!(k, EntityKind::LwPolyline(_)));

    // The source layout's boundary moves its own hatch and leaves the copy's alone.
    s.execute("move", &json!({ "handles": [outer], "delta": [0, 5] })).unwrap();
    assert!(close(bounds(&hatch(&s, &h)).min.y, 25.0));
    let on_copy = hatch(&s, &copy);
    assert!(on_copy.associative);
    assert_eq!(bounds(&on_copy), bounds(&original), "the copy stays with its own boundary");

    // The copy's hatch follows the copied boundary, also without the source layout.
    s.execute("layout.delete", &json!({ "name": "Layout1" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Copy" })).unwrap();
    s.execute("move", &json!({ "handles": [copied_outer], "delta": [0, -5] })).unwrap();
    let on_copy = hatch(&s, &copy);
    assert!(on_copy.associative);
    assert!(close(bounds(&on_copy).min.y, 15.0), "{:?}", bounds(&on_copy));
    assert_eq!(on_copy.loops.len(), 2, "the island is still there");
}

/// A hatch read from a file can have an MTEXT as an island. Filled again, it goes around the box of
/// the text in the drawing, not around the tighter outline a click picks the text by.
#[test]
fn a_hatch_around_an_mtext_keeps_to_the_box_of_the_text() {
    let mut s = Session::new();
    let r = handle(&s.execute("rectang", &json!({ "p1": [-10, -10], "p2": [30, 10] })).unwrap());
    s.execute("mtext", &json!({ "at": [0, 0], "text": "SECTION A-A", "height": 1, "width": 10 })).unwrap();
    let text = s.doc().unwrap().model.last().unwrap().handle;
    let h = handle(&s.execute("hatch", &json!({ "handles": [r] })).unwrap());
    let island = [[-1.0, -3.0], [11.0, -3.0], [11.0, 1.0], [-1.0, 1.0]].map(|[x, y]| PolyVertex::new(Vec2::new(x, y)));
    s.doc_mut()
        .unwrap()
        .modify_entity(Handle::parse_hex(&h).unwrap(), |e| {
            let EntityKind::Hatch(x) = &mut e.kind else { panic!() };
            x.loops.push(HatchLoop { vertices: island.to_vec(), outer: false, boundary_flags: None, sources: vec![text] });
        })
        .unwrap();
    s.execute("move", &json!({ "handles": [text.hex()], "delta": [3, 0] })).unwrap();
    let hh = hatch(&s, &h);
    assert!(hh.associative && hh.loops.len() == 2, "{hh:?}");
    let around = Bounds2::from_points(outline(&hh.loops[1]));
    let d = s.doc().unwrap();
    let text_box = cadcraft_engine::doc::entity_bounds(d, d.entity(text).unwrap(), 0);
    assert!(around.min.dist(text_box.min) < 1e-6 && around.max.dist(text_box.max) < 1e-6, "{around:?}, the text {text_box:?}");
}

/// A hatch lies at the height of its boundary, picked or selected, associative or not; between
/// objects at different heights it lies on the ground.
#[test]
fn a_hatch_lies_at_the_height_of_its_boundary() {
    let at = |z: f64, p: Value| {
        let mut s = Session::new();
        let outer = handle(&s.execute("pline", &json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true})).unwrap());
        let island = handle(&s.execute("circle", &json!({"center": [5, 5], "radius": 2})).unwrap());
        s.execute("change", &json!({"handles": [outer], "elevation": 9})).unwrap();
        s.execute("change", &json!({"handles": [island], "elevation": z})).unwrap();
        let mut p = p;
        if p.get("points").is_none() {
            p["handles"] = json!([outer, island]);
        }
        let h = s.execute("hatch", &p).unwrap();
        hatch(&s, h["handles"][0].as_str().unwrap()).elevation
    };
    for p in [json!({}), json!({"points": [[1, 1]]}), json!({"associative": false})] {
        assert_eq!(at(9.0, p.clone()), 9.0, "{p}");
        assert_eq!(at(4.0, p.clone()), 0.0, "{p}: boundaries at two heights");
    }
}

/// A room inside a block is hatched at the height the block's reference draws it at, not at the
/// reference's own: the block's base point, the Z scale and the references in between count.
#[test]
fn a_hatch_in_a_block_lies_at_the_height_the_room_is_drawn_at() {
    /// A polyline from corner `a` to corner `b`, at `z`.
    fn rect(a: f64, b: f64, z: f64) -> EntityKind {
        let vertices = [(a, a), (b, a), (b, b), (a, b)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        EntityKind::LwPolyline(LwPolyline { vertices, closed: true, const_width: 0.0, elevation: z, plinegen: false })
    }
    fn insert(block: &str, z: f64, scale_z: f64) -> EntityKind {
        let (insert, scale) = (Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 1.0, scale_z));
        EntityKind::Insert(Insert { block: block.into(), insert, scale, ..Insert::default() })
    }
    // Each block is its base point's Z and its objects; the last is the one inserted.
    let hatched = |blocks: Vec<(&str, f64, Vec<EntityKind>)>, z: f64, scale_z: f64| {
        let mut s = Session::new();
        let mut top = "";
        for (name, base, kinds) in blocks {
            let mut b = Block { base: Vec3::new(0.0, 0.0, base), ..Block::new(name) };
            kinds.into_iter().enumerate().for_each(|(i, k)| b.entities.push(Entity::new(Handle(0x900 + i as u64), k)));
            s.doc_mut().unwrap().blocks.insert(name.into(), Arc::new(b));
            top = name;
        }
        s.add_entity(insert(top, z, scale_z)).unwrap();
        s.start("hatch").unwrap();
        s.input(cadcraft_engine::Input::Point(Vec2::new(1.0, 1.0))).unwrap();
        let shown = s.preview(Vec2::ZERO).iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.elevation) } else { None });
        s.input(cadcraft_engine::Input::Enter).unwrap();
        let made = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.elevation) } else { None });
        assert_eq!(shown, made, "the preview is at the height of the hatch");
        made.unwrap()
    };
    let room = |z: f64| rect(0.0, 10.0, z);
    let table = || rect(4.0, 6.0, 0.75);
    assert!(close(hatched(vec![("Room", 6.0, vec![room(0.0)])], 6.0, 1.0), 0.0), "the base point cancels the insertion point");
    assert!(close(hatched(vec![("Room", 0.0, vec![room(0.0)])], 6.0, 1.0), 6.0), "a block based at 0");
    assert!(close(hatched(vec![("Room", 6.0, vec![room(0.0), table()])], 6.0, 1.0), 0.0), "an object that is no boundary doesn't count");
    assert!(close(hatched(vec![("Room", 1.0, vec![room(3.0)])], 6.0, 2.0), 10.0), "Z scale 2");
    assert!(close(hatched(vec![("Room", 1.0, vec![room(3.0)])], 6.0, -2.0), 2.0), "Z scale -2");
    let nested = || vec![("Room", 1.0, vec![room(3.0)]), ("Floor", 4.0, vec![insert("Room", 5.0, 3.0)])];
    assert!(close(hatched(nested(), 6.0, 1.0), 13.0), "nested: 3 is at 11 in Floor, 7 above its base");
    assert!(close(hatched(nested(), 6.0, 2.0), 20.0), "nested, Z scale 2");
    // A round room is traced along chords, and a wall that only ends at it is no boundary of it.
    let round = EntityKind::Circle(Circle { center: Vec3::new(0.0, 0.0, 0.0), radius: 10.0 });
    let beside = EntityKind::Line(Line { a: Vec3::new(10.0, 0.0, 2.0), b: Vec3::new(20.0, 0.0, 2.0) });
    assert!(close(hatched(vec![("Room", 6.0, vec![round, beside])], 6.0, 1.0), 0.0), "a round room");
    // A wide polyline bounds the room with its sides, alone and next to a thin line.
    let wide = |closed: bool| {
        let mut e = room(0.0);
        if let EntityKind::LwPolyline(p) = &mut e {
            (p.const_width, p.closed) = (0.5, closed);
        }
        e
    };
    assert!(close(hatched(vec![("Room", 6.0, vec![wide(true)])], 6.0, 1.0), 0.0), "wide walls");
    let thin = EntityKind::Line(Line { a: Vec3::new(0.0, 10.0, 2.0), b: Vec3::new(0.0, 0.0, 2.0) });
    assert!(close(hatched(vec![("Room", 0.0, vec![wide(false), thin])], 6.0, 1.0), 6.0), "wide walls and a line at another height");
    let wall = |a: (f64, f64), b: (f64, f64), z: f64| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, z), b: Vec3::new(b.0, b.1, z) });
    let walls = |z: f64| {
        let c = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        vec![wall(c[0], c[1], z), wall(c[1], c[2], 0.0), wall(c[2], c[3], 0.0), wall(c[3], c[0], 0.0)]
    };
    // A solid fill bounds the room where nothing else does; inside walls, its height is its own.
    let fill = |z: f64, vs: [(f64, f64); 4]| {
        let vertices = vs.map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        EntityKind::Hatch(Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops: vec![HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: z,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        })
    };
    let strip = |z: f64| fill(z, [(-1.0, 0.0), (0.0, 0.0), (0.0, 10.0), (-1.0, 10.0)]);
    let open = || walls(0.0).into_iter().take(3);
    assert!(close(hatched(vec![("Room", 6.0, open().chain([strip(0.0)]).collect())], 6.0, 1.0), 0.0), "a fill for a wall");
    assert!(close(hatched(vec![("Room", 6.0, open().chain([strip(2.0)]).collect())], 6.0, 1.0), 6.0), "a fill at another height");
    let floor = fill(2.0, [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
    assert!(close(hatched(vec![("Room", 6.0, vec![floor, room(0.0)])], 6.0, 1.0), 0.0), "a fill inside the walls");
    let corners = [(0.0, 0.0), (10.0, 0.0), (0.0, 10.0), (10.0, 10.0)].map(|(x, y)| Vec3::new(x, y, 2.0));
    let solid = EntityKind::Solid(Solid { corners });
    // A clip wholly inside a fill creates four new edges. The outer reference places them.
    let clip = ClipBoundary::new(vec![Vec2::new(2.0, 2.0), Vec2::new(6.0, 6.0)]);
    let cut = Insert { block: "Slab".into(), insert: Vec3::new(-3.0, -3.0, 0.0), clip: Some(clip), ..Insert::default() };
    let blocks = vec![("Slab", 0.0, vec![solid.clone()]), ("Room", 6.0, vec![EntityKind::Insert(cut)])];
    assert!(close(hatched(blocks, 6.0, 1.0), corners[0].z), "the cut edges of a fill");
    assert!(close(hatched(vec![("Room", 6.0, vec![solid, room(0.0)])], 6.0, 1.0), 0.0), "a SOLID inside the walls");
    // Walls at two heights share no plane: the hatch stays at the reference's height.
    assert!(close(hatched(vec![("Room", 6.0, walls(0.0))], 6.0, 1.0), 0.0), "four lines");
    assert!(close(hatched(vec![("Room", 6.0, walls(2.0))], 6.0, 1.0), 6.0), "lines at two heights");
}

/// The same room is bounded by the floor when its walls are clipped away, and by the
/// walls when the clip is inverted. Neither is at the insertion height.
#[test]
fn a_hatch_ignores_walls_hidden_by_a_nested_clip() {
    let wall = |x, y| Vec3::new(x, y, 3.0);
    let points = [wall(0.0, 0.0), wall(10.0, 0.0), wall(10.0, 10.0), wall(0.0, 10.0)];
    let corners = [(0.0, 0.0), (10.0, 0.0), (0.0, 10.0), (10.0, 10.0)].map(|(x, y)| Vec3::new(x, y, 2.0));
    for (inverted, expected) in [(false, corners[0].z), (true, points[0].z)] {
        let mut s = Session::new();
        s.execute("setvar", &json!({"name": "XCLIPFRAME", "value": 0})).unwrap();
        let mut details = Block::new("Details");
        for (i, (a, b)) in points.into_iter().zip(points.into_iter().cycle().skip(1)).enumerate() {
            details.entities.push(Entity::new(Handle(0x900 + i as u64), EntityKind::Line(Line { a, b })));
        }
        details.entities.push(Entity::new(Handle(0x904), EntityKind::Line(Line { a: wall(20.0, 0.0), b: wall(30.0, 0.0) })));
        let mut room = Block::new("Room");
        let clip = ClipBoundary { inverted, ..ClipBoundary::new(vec![Vec2::new(19.0, -1.0), Vec2::new(31.0, 1.0)]) };
        let inner = Insert { block: "Details".into(), clip: Some(clip), ..Insert::default() };
        room.entities.push(Entity::new(Handle(0x905), EntityKind::Insert(inner)));
        room.entities.push(Entity::new(Handle(0x906), EntityKind::Solid(Solid { corners })));
        let d = s.doc_mut().unwrap();
        d.blocks.insert("Details".into(), Arc::new(details));
        d.blocks.insert("Room".into(), Arc::new(room));
        s.add_entity(EntityKind::Insert(Insert { block: "Room".into(), ..Insert::default() })).unwrap();
        s.start("hatch").unwrap();
        s.input(cadcraft_engine::Input::Point(Vec2::new(5.0, 5.0))).unwrap();
        let elevation = |e: &Entity| if let EntityKind::Hatch(h) = &e.kind { Some(h.elevation) } else { None };
        let shown = s.preview(Vec2::ZERO).iter().find_map(elevation);
        s.input(cadcraft_engine::Input::Enter).unwrap();
        let d = s.doc().unwrap();
        let made = d.model.iter().find_map(|e| elevation(e));
        let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
        assert_eq!([shown, made, reopened.model.iter().find_map(|e| elevation(e))], [Some(expected); 3], "inverted={inverted}");
    }
}

/// An XLINE or a RAY that closes a room in a block counts as its walls do: the hatch is at their
/// height when the line is level with them, and at the reference's otherwise.
#[test]
fn a_hatch_closed_by_an_infinite_line_in_a_block_takes_its_height_into_account() {
    let wall = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 3.0), b: Vec3::new(b.0, b.1, 3.0) });
    let line = |z: f64, rise: f64| RayLine { base: Vec3::new(0.0, 0.0, z), dir: Vec3::new(1.0, 0.0, rise) };
    for (x, clipped) in [(0.0, false), (5000.0, false), (5000.0, true)] {
        for (closing, level) in [
            (EntityKind::XLine(line(3.0, 0.0)), true),
            (EntityKind::Ray(line(3.0, 0.0)), true),
            (EntityKind::XLine(line(5.0, 0.0)), false),
            (EntityKind::Ray(line(5.0, 0.0)), false),
            (EntityKind::XLine(line(3.0, 1.0)), false),
        ] {
            let mut s = Session::new();
            let mut b = Block::new("Room");
            let kinds = [wall((10.0, 0.0), (10.0, 10.0)), wall((10.0, 10.0), (0.0, 10.0)), wall((0.0, 10.0), (0.0, 0.0)), closing.clone()];
            kinds.into_iter().enumerate().for_each(|(i, k)| b.entities.push(Entity::new(Handle(0x900 + i as u64), k)));
            s.doc_mut().unwrap().blocks.insert("Room".into(), Arc::new(b));
            let at = Vec3::new(x, 0.0, 6.0);
            let clip = clipped.then(|| ClipBoundary::new(vec![Vec2::new(-1.0, -1.0), Vec2::new(11.0, 11.0)]));
            s.add_entity(EntityKind::Insert(Insert { block: "Room".into(), insert: at, clip, ..Insert::default() })).unwrap();
            s.start("hatch").unwrap();
            s.input(cadcraft_engine::Input::Point(Vec2::new(x + 5.0, 5.0))).unwrap();
            s.input(cadcraft_engine::Input::Enter).unwrap();
            let made = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.elevation) } else { None });
            let expected = if level { at.z + 3.0 } else { at.z };
            assert!(close(made.unwrap(), expected), "{made:?} at x={x}, clipped={clipped}, {closing:?}");
        }
    }
}

/// The preview follows an edit made while HATCH waits, as the hatch made then does.
#[test]
fn the_preview_of_a_hatch_follows_its_boundary_to_another_height() {
    let mut s = Session::new();
    let c = handle(&s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap());
    s.start("hatch").unwrap();
    s.input(cadcraft_engine::Input::Point(Vec2::ZERO)).unwrap();
    let shown = |s: &Session| s.preview(Vec2::ZERO).iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.elevation) } else { None });
    assert_eq!(shown(&s), Some(0.0));
    s.execute("change", &json!({"handles": [c], "elevation": 4})).unwrap();
    assert_eq!(shown(&s), Some(4.0));
}

/// A boundary picked twice, inside a block's fill and as a polyline over it, is one loop in the
/// hatch made, and so in the height its preview shows.
#[test]
fn the_preview_of_a_hatch_merges_a_boundary_picked_twice() {
    let mut s = Session::new();
    let corners = [(0.0, 0.0), (10.0, 0.0), (0.0, 10.0), (10.0, 10.0)].map(|(x, y)| Vec3::new(x, y, 2.0));
    let mut b = Block { base: Vec3::new(0.0, 0.0, 6.0), ..Block::new("Fill") };
    b.entities.push(Entity::new(Handle(0x900), EntityKind::Solid(Solid { corners })));
    s.doc_mut().unwrap().blocks.insert("Fill".into(), Arc::new(b));
    s.add_entity(EntityKind::Insert(Insert { block: "Fill".into(), insert: Vec3::new(0.0, 0.0, 6.0), ..Insert::default() })).unwrap();
    s.start("hatch").unwrap();
    s.input(cadcraft_engine::Input::Point(Vec2::new(1.0, 1.0))).unwrap();
    let shown = |s: &Session| s.preview(Vec2::ZERO).iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.elevation) } else { None });
    assert_eq!(shown(&s), Some(2.0), "the fill's height");
    let p = handle(&s.execute("pline", &json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true})).unwrap());
    s.execute("change", &json!({"handles": [p], "elevation": 4})).unwrap();
    s.input(cadcraft_engine::Input::Keyword("Select objects".into())).unwrap();
    s.input(cadcraft_engine::Input::Pick(vec![Handle::parse_hex(&p).unwrap()])).unwrap();
    let preview = shown(&s);
    s.input(cadcraft_engine::Input::Enter).unwrap();
    let made = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.elevation) } else { None });
    assert_eq!(preview, made);
}

/// An annotative reference is drawn larger than it is stored; its room is found all the same.
#[test]
fn a_hatch_in_an_annotative_block_lies_at_the_height_the_room_is_drawn_at() {
    let mut s = Session::new();
    let mut b = Block { base: Vec3::new(0.0, 0.0, 6.0), annotative: true, ..Block::new("Tag") };
    b.entities.push(Entity::new(Handle(0x900), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 5.0 })));
    let d = s.doc_mut().unwrap();
    d.blocks.insert("Tag".into(), Arc::new(b));
    let half = d.anno_scale("1:2").cloned().unwrap();
    d.header.set("CANNOSCALE", cadcraft_engine::doc::HVal::Str("1:2".into()));
    let common = cadcraft_engine::doc::Common { anno_scales: vec![half], ..Default::default() };
    let tag = Insert { block: "Tag".into(), insert: Vec3::new(0.0, 0.0, 14.0), ..Insert::default() };
    d.add(&cadcraft_engine::doc::Space::Model, common, EntityKind::Insert(tag)).unwrap();
    let h = handle(&s.execute("hatch", &json!({"points": [[0, 0]]})).unwrap());
    let h = hatch(&s, &h);
    assert!(bounds(&h).width() > 15.0, "drawn at twice its size");
    assert!(close(h.elevation, 2.0), "14 less twice the base point's 6, not {}", h.elevation);
}

/// With HPSEPARATE each hatch of the preview lies at the height of its own boundary, as the
/// hatches made from it do.
#[test]
fn separate_hatches_show_at_their_own_heights_before_they_are_made() {
    let mut s = Session::new();
    for (x, z) in [(0, 9), (20, 4)] {
        let c = handle(&s.execute("circle", &json!({"center": [x, 0], "radius": 5})).unwrap());
        s.execute("change", &json!({"handles": [c], "elevation": z})).unwrap();
    }
    s.execute("setvar", &json!({"name": "HPSEPARATE", "value": 1})).unwrap();
    s.start("hatch").unwrap();
    for x in [0.0, 20.0] {
        s.input(cadcraft_engine::Input::Point(Vec2::new(x, 0.0))).unwrap();
    }
    let heights = |kinds: Vec<EntityKind>| -> Vec<f64> {
        kinds.iter().filter_map(|k| if let EntityKind::Hatch(h) = k { Some(h.elevation) } else { None }).collect()
    };
    assert_eq!(heights(s.preview(Vec2::ZERO).into_iter().map(|e| e.kind).collect()), [9.0, 4.0], "shown");
    s.input(cadcraft_engine::Input::Enter).unwrap();
    let mut made = heights(s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect());
    made.sort_by(f64::total_cmp);
    assert_eq!(made, [4.0, 9.0], "made");
}

/// Objects picked under "Select objects" show the hatches they will make: one each with
/// HPSEPARATE on, one for all of them with it off.
#[test]
fn hatches_of_selected_objects_show_before_they_are_made() {
    for (separate, hatches) in [(1, 2), (0, 1)] {
        let mut s = Session::new();
        let circles = [0, 20].map(|x| {
            let h = handle(&s.execute("circle", &json!({"center": [x, 0], "radius": 5})).unwrap());
            Handle::parse_hex(&h).unwrap()
        });
        s.execute("setvar", &json!({"name": "HPSEPARATE", "value": separate})).unwrap();
        s.start("hatch").unwrap();
        s.input(cadcraft_engine::Input::Keyword("Select objects".into())).unwrap();
        s.input(cadcraft_engine::Input::Pick(circles.to_vec())).unwrap();
        let loops = |kinds: Vec<EntityKind>| -> Vec<usize> {
            kinds.iter().filter_map(|k| if let EntityKind::Hatch(h) = k { Some(h.loops.len()) } else { None }).collect()
        };
        let shown = loops(s.preview(Vec2::ZERO).into_iter().map(|e| e.kind).collect());
        assert_eq!((shown.len(), shown.iter().sum::<usize>()), (hatches, 2), "shown with HPSEPARATE {separate}");
        s.input(cadcraft_engine::Input::Enter).unwrap();
        assert_eq!(loops(s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect()), shown, "made");
    }
}
