//! A hatch's own `entget` list makes the hatch again: `entmod` takes it and `entmake` copies it
//! (#4784).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::{Entity, EntityKind, Handle, Hatch};
use cadcraft_geom::Vec3;
use serde_json::json;

/// An associative ANSI31 hatch inside a rectangle (`round`: inside a circle, whose boundary has
/// bulges), and its handle.
fn hatched(round: bool) -> (Session, String) {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::new();
    if round {
        s.execute("circle", &json!({ "center": [5, 5], "radius": 5 })).unwrap();
    } else {
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    }
    let r = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31", "associative": true })).unwrap();
    let hatch = r["handle"].as_str().unwrap().to_string();
    (s, hatch)
}

fn entity(s: &Session, h: &str) -> Entity {
    Entity::clone(s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap())
}

fn hatch_of(e: &Entity) -> &Hatch {
    match &e.kind {
        EntityKind::Hatch(h) => h,
        other => panic!("not a hatch: {other:?}"),
    }
}

/// Whether a LISP call answered something other than nil; a call that ends in an error has no
/// answer.
fn answers(s: &mut Session, code: &str) -> bool {
    s.execute("lisp", &json!({ "code": code })).unwrap()["value"].as_str().is_some_and(|v| v != "nil")
}

/// The vertices of a hatch's first loop, rounded and in order of x then y.
fn corners(h: &Hatch) -> Vec<(i64, i64)> {
    let mut v: Vec<_> = h.loops.first().into_iter().flat_map(|l| l.vertices.iter().map(|v| (v.p.x.round() as i64, v.p.y.round() as i64))).collect();
    v.sort_unstable();
    v
}

#[test]
fn entmod_takes_a_hatchs_own_list_and_keeps_its_boundary() {
    for round in [false, true] {
        let (mut s, hatch) = hatched(round);
        let before = entity(&s, &hatch);
        assert!(answers(&mut s, &format!(r#"(entmod (entget (handent "{hatch}")))"#)), "round {round}: the unchanged list");
        let after = entity(&s, &hatch);
        let (was, now) = (hatch_of(&before), hatch_of(&after));
        let outline = |h: &Hatch| h.loops.iter().map(|l| l.vertices.clone()).collect::<Vec<_>>();
        assert_eq!(outline(now), outline(was), "round {round}: the same boundary");
        // The hatch still follows the object it was made from.
        let sources = |h: &Hatch| h.loops.iter().map(|l| l.sources.clone()).collect::<Vec<_>>();
        assert!(sources(was).iter().any(|l| !l.is_empty()), "round {round}: the hatch is linked to its boundary object");
        assert_eq!(sources(now), sources(was), "round {round}");
        // An edit of the list changes the hatch: its pattern scale (41) and its layer (8).
        let edit =
            format!(r#"(setq e (entget (handent "{hatch}"))) (entmod (subst (cons 8 "FILL") (assoc 8 e) (subst (cons 41 3.0) (assoc 41 e) e)))"#);
        assert!(answers(&mut s, &edit), "round {round}: an edited list");
        let edited = entity(&s, &hatch);
        assert!((hatch_of(&edited).scale - 3.0).abs() < 1e-9, "round {round}: the scale the list gave, was {}", now.scale);
        assert_eq!(edited.common.layer, "FILL", "round {round}");
    }
}

/// A list that moves a corner gives the hatch that outline, and the hatch is then no longer linked
/// to the rectangle it was made from, as any hatch reshaped on its own: a later change of the
/// rectangle would put the rectangle back.
#[test]
fn entmod_unlinks_a_loop_whose_outline_the_list_changes() {
    let (mut s, hatch) = hatched(false);
    let edit = format!(r#"(setq e (entget (handent "{hatch}"))) (entmod (subst '(10 14.0 0.0) '(10 10.0 0.0) e))"#);
    assert!(answers(&mut s, &edit));
    let edited = entity(&s, &hatch);
    let h = hatch_of(&edited);
    assert!(corners(h).contains(&(14, 0)) && !corners(h).contains(&(10, 0)), "{:?}", corners(h));
    assert!(h.loops.iter().all(|l| l.sources.is_empty()), "{:?}", h.loops);
}

/// The same typed at the command line, where no command runs around the expression: the hatch is
/// unlinked too, so a later move of the rectangle leaves it with the outline the list gave.
#[test]
fn entmod_at_the_command_line_unlinks_a_loop_whose_outline_the_list_changes() {
    let (mut s, hatch) = hatched(false);
    let rectangle = s.doc().unwrap().model.iter().find(|e| !matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle.hex();
    s.cmdline(&format!(r#"(setq e (entget (handent "{hatch}")))"#)).unwrap();
    s.cmdline("(entmod (subst '(10 14.0 0.0) '(10 10.0 0.0) e))").unwrap();
    let edited = entity(&s, &hatch);
    let h = hatch_of(&edited);
    assert!(corners(h).contains(&(14, 0)), "{:?}", corners(h));
    assert!(!h.associative && h.loops.iter().all(|l| l.sources.is_empty()), "{:?}", h.loops);
    s.execute("move", &json!({ "handles": [rectangle], "from": [0, 0], "to": [0, 50] })).unwrap();
    assert_eq!(corners(hatch_of(&entity(&s, &hatch))), corners(h), "the hatch stays where the list put it");
}

#[test]
fn entmake_copies_a_hatch_from_its_list() {
    let (mut s, hatch) = hatched(false);
    let count = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Hatch(_))).count();
    assert!(answers(&mut s, &format!(r#"(entmake (entget (handent "{hatch}")))"#)));
    assert_eq!(count(&s), 2);
    let copy = s.doc().unwrap().model.iter().last().unwrap().clone();
    assert_eq!(corners(hatch_of(&copy)), corners(hatch_of(&entity(&s, &hatch))));
    // The list holds no objects for the loops, so the copy is linked to none and is not
    // associative, whatever group 71 says; the hatch it was copied from still is.
    assert!(!hatch_of(&copy).associative && hatch_of(&copy).loops.iter().all(|l| l.sources.is_empty()), "{:?}", hatch_of(&copy));
    assert!(hatch_of(&entity(&s, &hatch)).associative);
}

/// A list that leaves the outline of every loop as it was but turns associativity (71) off, gives
/// a loop the other role (92) or moves the hatch to another elevation does not leave the hatch
/// linked: HATCHEDIT would take the links it kept for live ones.
#[test]
fn entmod_unlinks_a_hatch_the_list_makes_not_associative_or_changes_otherwise() {
    let cases = [
        ("associativity off", "(subst '(71 . 0) '(71 . 1) e)"),
        ("loop role", "(subst '(92 . 2) '(92 . 3) e)"),
        ("elevation", "(subst '(10 0.0 0.0 2.0) '(10 0.0 0.0 0.0) e)"),
    ];
    for (what, edited) in cases {
        let (mut s, hatch) = hatched(false);
        assert!(hatch_of(&entity(&s, &hatch)).associative, "{what}");
        s.cmdline(&format!(r#"(setq e (entget (handent "{hatch}")))"#)).unwrap();
        s.cmdline(&format!("(entmod {edited})")).unwrap();
        let after = entity(&s, &hatch);
        let h = hatch_of(&after);
        assert!(!h.associative && h.loops.iter().all(|l| l.sources.is_empty()), "{what}: {h:?}");
        assert_eq!(corners(h), vec![(0, 0), (0, 10), (10, 0), (10, 10)], "{what}: the outline stays");
    }
}

/// A boundary given as edges, each end a point of the list: the hatch has the rectangle they draw.
#[test]
fn entmake_reads_a_hatchs_edges_from_list_points() {
    let (mut s, _) = hatched(false);
    let edges = [[0, 0, 20, 0], [20, 0, 20, 30], [20, 30, 0, 30], [0, 30, 0, 0]]
        .map(|[x0, y0, x1, y1]| format!("(72 . 1) (10 {x0}.0 {y0}.0) (11 {x1}.0 {y1}.0)"))
        .join(" ");
    let list = format!(
        r#"(entmake '((0 . "HATCH") (100 . "AcDbEntity") (8 . "0") (100 . "AcDbHatch") (10 0.0 0.0 0.0) (210 0.0 0.0 1.0) (2 . "SOLID") (70 . 1) (71 . 0) (91 . 1) (92 . 1) (93 . 4) {edges} (97 . 0) (75 . 0) (76 . 1) (98 . 0)))"#
    );
    assert!(answers(&mut s, &list));
    let made = s.doc().unwrap().model.iter().last().unwrap().clone();
    assert_eq!(corners(hatch_of(&made)), [(0, 0), (0, 30), (20, 0), (20, 30)]);
}

/// A polyline drawn back to its first point without being closed is a boundary too, and a hatch
/// made from it keeps the repeated point (or points: the last one may be there twice). Its
/// unchanged list still leaves the hatch linked.
#[test]
fn entmod_keeps_the_link_to_a_polyline_drawn_back_to_its_start() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    for repeats in [1, 2] {
        let mut s = Session::new();
        let mut vertices = vec![[0, 0], [10, 0], [10, 10], [0, 10]];
        vertices.resize(4 + repeats, [0, 0]);
        let pl = s.execute("pline", &json!({ "vertices": vertices })).unwrap();
        let r = s.execute("hatch", &json!({ "handles": [pl["handle"]], "pattern": "ANSI31", "associative": true })).unwrap();
        let hatch = r["handle"].as_str().unwrap().to_string();
        let sources = |h: &Hatch| h.loops.iter().map(|l| l.sources.clone()).collect::<Vec<_>>();
        let was = sources(hatch_of(&entity(&s, &hatch)));
        assert!(was.iter().any(|l| !l.is_empty()), "the hatch is linked to the polyline");
        for typed in [false, true] {
            let code = format!(r#"(entmod (entget (handent "{hatch}")))"#);
            if typed {
                s.cmdline(&code).unwrap();
            } else {
                assert!(answers(&mut s, &code));
            }
            assert_eq!(sources(hatch_of(&entity(&s, &hatch))), was, "start repeated {repeats} times, typed at the command line: {typed}");
        }
    }
}

/// Far from the origin a small move of a corner is still a changed outline: the hatch is unlinked
/// there as it is near the origin, and its unchanged list still leaves it linked.
#[test]
fn entmod_far_from_the_origin_unlinks_a_loop_a_small_edit_changes() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::new();
    let rect = s.execute("rectang", &json!({ "p1": [1_000_000_000, 0], "p2": [1_000_000_010, 10] })).unwrap();
    let r = s.execute("hatch", &json!({ "handles": [rect["handle"]], "pattern": "ANSI31", "associative": true })).unwrap();
    let hatch = r["handle"].as_str().unwrap().to_string();
    let linked = |s: &Session| hatch_of(&entity(s, &hatch)).loops.iter().any(|l| !l.sources.is_empty());
    assert!(linked(&s), "the hatch is linked to the rectangle");
    s.cmdline(&format!(r#"(setq e (entget (handent "{hatch}")))"#)).unwrap();
    s.cmdline("(entmod e)").unwrap();
    assert!(linked(&s), "the unchanged list");
    s.cmdline("(entmod (subst '(10 1000000010.5 0.0) '(10 1000000010.0 0.0) e))").unwrap();
    assert!(!linked(&s), "a corner moved by half a unit");
}

/// The pattern lines a hatch is written with (each line's angle, base point, offset and dashes
/// as drawn), rounded.
fn drawn_lines(s: &Session, h: &str) -> Vec<(i32, i64)> {
    let (_, tags) = cadcraft_io::entity_groups(s.doc().unwrap(), &entity(s, h));
    tags.iter().filter(|t| matches!(t.code, 53 | 43 | 44 | 45 | 46 | 49)).map(|t| (t.code, (t.f64() * 1e6).round() as i64)).collect()
}

/// A list that changes only the pattern scale (41), the angle (52) or the pattern name (2)
/// still holds the lines as they were drawn before. The hatch is then drawn as HATCHEDIT with
/// that scale, angle or pattern draws it, not with the old lines under the new value.
#[test]
fn entmod_of_the_scale_angle_or_pattern_draws_as_hatchedit_does() {
    let edits = [
        ("(cons 41 3.0) (assoc 41 e)", json!({ "scale": 3 })),
        ("(cons 52 (/ pi 6)) (assoc 52 e)", json!({ "angle": 30 })),
        (r#"(cons 2 "ANSI37") (assoc 2 e)"#, json!({ "pattern": "ANSI37" })),
    ];
    for (subst, hatchedit) in edits {
        let (mut by_list, hatch) = hatched(false);
        let first = drawn_lines(&by_list, &hatch);
        assert!(answers(&mut by_list, &format!(r#"(setq e (entget (handent "{hatch}"))) (entmod (subst {subst} e))"#)), "{subst}");
        let (mut by_command, other) = hatched(false);
        let mut params = hatchedit.clone();
        params["handles"] = json!([other]);
        by_command.execute("hatchedit", &params).unwrap();
        let edited = drawn_lines(&by_list, &hatch);
        assert_ne!(edited, first, "{subst}: the lines change");
        assert_eq!(edited, drawn_lines(&by_command, &other), "{subst}: as HATCHEDIT {hatchedit} draws it");
    }
    // Back at the first scale the hatch has its first lines again.
    let (mut s, hatch) = hatched(false);
    let first = drawn_lines(&s, &hatch);
    assert!(answers(&mut s, &format!(r#"(setq e (entget (handent "{hatch}"))) (entmod (subst (cons 41 3.0) (assoc 41 e) e))"#)));
    s.execute("hatchedit", &json!({ "handles": [hatch], "scale": 1 })).unwrap();
    assert_eq!(drawn_lines(&s, &hatch), first);
}

/// A pattern name that no library, file or other hatch defines keeps the lines the hatch had,
/// under the new name, and a scale given with it applies to them. A name that another hatch in
/// the drawing carries the lines of takes those lines, as HATCHEDIT's pattern edit does.
#[test]
fn entmod_of_a_pattern_name_takes_the_lines_the_drawing_has_for_it() {
    // A name nothing defines.
    let (mut s, hatch) = hatched(false);
    let first = drawn_lines(&s, &hatch);
    assert!(answers(&mut s, &format!(r#"(setq e (entget (handent "{hatch}"))) (entmod (subst (cons 2 "FOO") (assoc 2 e) e))"#)));
    assert_eq!(hatch_of(&entity(&s, &hatch)).pattern, "FOO");
    assert!(!first.is_empty());
    assert_eq!(drawn_lines(&s, &hatch), first, "the hatch's lines under the new name");
    // The same with another scale in the list.
    let (mut s, hatch) = hatched(false);
    let edit = format!(r#"(setq e (entget (handent "{hatch}"))) (entmod (subst (cons 2 "FOO") (assoc 2 e) (subst (cons 41 3.0) (assoc 41 e) e)))"#);
    assert!(answers(&mut s, &edit));
    let (mut scaled, other) = hatched(false);
    scaled.execute("hatchedit", &json!({ "handles": [other], "scale": 3 })).unwrap();
    assert_eq!(drawn_lines(&s, &hatch), drawn_lines(&scaled, &other), "the hatch's lines at the new scale");
    // A name another hatch carries the lines of: an ANSI37 hatch renamed to BAR.
    let (mut s, hatch) = hatched(false);
    s.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 10] })).unwrap();
    let r = s.execute("hatch", &json!({ "points": [[25, 5]], "pattern": "ANSI37" })).unwrap();
    let named = r["handle"].as_str().unwrap().to_string();
    for h in [&named, &hatch] {
        assert!(answers(&mut s, &format!(r#"(setq e (entget (handent "{h}"))) (entmod (subst (cons 2 "BAR") (assoc 2 e) e))"#)), "{h}");
    }
    assert_eq!(hatch_of(&entity(&s, &hatch)).pattern, "BAR");
    assert_ne!(drawn_lines(&s, &hatch), first);
    assert_eq!(drawn_lines(&s, &hatch), drawn_lines(&s, &named), "the lines the other BAR hatch has");
}

/// An associative hatch facing down Z (normal 0 0 -1, as one of a mirrored drawing) inside a
/// rectangle at world height 2. Its stored elevation runs along its normal, so it is -2.
fn face_down_hatch() -> (Session, String) {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let rectangle = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(rectangle, |e| {
            if let EntityKind::LwPolyline(p) = &mut e.kind {
                p.elevation = 2.0;
            }
        })
        .unwrap();
    let r = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "ANSI31", "associative": true })).unwrap();
    let hatch = r["handle"].as_str().unwrap().to_string();
    s.doc_mut()
        .unwrap()
        .modify_entity(Handle::parse_hex(&hatch).unwrap(), |e| {
            e.common.extrusion = Vec3::new(0.0, 0.0, -1.0);
            if let EntityKind::Hatch(h) = &mut e.kind {
                h.elevation = -2.0;
            }
        })
        .unwrap();
    (s, hatch)
}

/// The height in the world of a hatch whose normal is along Z.
fn world_height(e: &Entity) -> f64 {
    hatch_of(e).elevation * e.common.extrusion.z
}

#[test]
fn entmod_of_the_unchanged_list_keeps_a_face_down_hatch_linked() {
    let (mut s, hatch) = face_down_hatch();
    let before = entity(&s, &hatch);
    let sources = |e: &Entity| hatch_of(e).loops.iter().map(|l| l.sources.clone()).collect::<Vec<_>>();
    assert!(sources(&before).iter().any(|l| !l.is_empty()));
    s.cmdline(&format!(r#"(setq e (entget (handent "{hatch}")))"#)).unwrap();
    s.cmdline("(setq r (entmod e))").unwrap();
    assert!(answers(&mut s, "r"), "entmod takes the unchanged list");
    let after = entity(&s, &hatch);
    assert!((world_height(&after) - 2.0).abs() < 1e-9, "{after:?}");
    assert!(hatch_of(&after).associative, "{after:?}");
    assert_eq!(sources(&after), sources(&before));
}

/// A list that moves a face-down hatch to another height, the one mirrored through Z = 0 included,
/// or moves a corner of it, still unlinks it.
#[test]
fn entmod_unlinks_a_face_down_hatch_the_list_moves() {
    let cases = [("mirrored height", "(subst '(10 0.0 0.0 -2.0) '(10 0.0 0.0 2.0) e)"), ("outline", "(subst '(10 14.0 0.0) '(10 10.0 0.0) e)")];
    for (what, edited) in cases {
        let (mut s, hatch) = face_down_hatch();
        s.cmdline(&format!(r#"(setq e (entget (handent "{hatch}")))"#)).unwrap();
        s.cmdline(&format!("(entmod {edited})")).unwrap();
        let after = entity(&s, &hatch);
        let h = hatch_of(&after);
        assert!(!h.associative && h.loops.iter().all(|l| l.sources.is_empty()), "{what}: {after:?}");
    }
}
