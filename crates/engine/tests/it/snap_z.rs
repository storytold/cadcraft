//! An object snap gives the point the Z of what it snapped to, as in AutoCAD (OSNAPZ 0): a line
//! drawn between a survey point and a contour runs from the point's level to the contour's
//! elevation instead of lying at z = 0. OSNAPZ 1 uses the current elevation; an unsnapped pick
//! stays at z = 0. LINE and POINT keep the Z of typed points too, and the flat objects (CIRCLE, ARC,
//! ELLIPSE, TEXT, PLINE, RECTANG) lie at the Z of their first point.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, LwPolyline, Point, Space};
use cadcraft_engine::geom::{PolyVertex, Spline, Vec2, Vec3};
use cadcraft_engine::snap::{self, mode};

fn survey(s: &mut Session) {
    s.add_entity(EntityKind::Point(Point { p: Vec3::new(0.0, 0.0, 1880.0), angle: 0.0 })).unwrap();
    s.add_entity(EntityKind::LwPolyline(LwPolyline {
        vertices: vec![PolyVertex::new(Vec2::new(10.0, 0.0)), PolyVertex::new(Vec2::new(10.0, 10.0))],
        closed: false,
        const_width: 0.0,
        elevation: 1881.0,
        plinegen: false,
    }))
    .unwrap();
    s.cmdline("zoom e").ok();
}

/// Click at `at` with the object snaps in `osmode`, as the canvas does.
fn click(s: &mut Session, at: Vec2, osmode: u32) {
    let ap = s.pixel_size() * 20.0;
    let hit = snap::osnap(s.doc().unwrap(), &Space::Model, at, ap, osmode, None, false).expect("a snap");
    s.input_snapped(hit).unwrap();
}

fn lines(s: &Session) -> Vec<(Vec3, Vec3)> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a, l.b)) } else { None }).collect()
}

#[test]
fn a_line_snapped_to_a_survey_point_and_a_contour_keeps_their_levels() {
    let mut s = Session::new();
    survey(&mut s);
    s.cmdline("line").unwrap();
    click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
    click(&mut s, Vec2::new(10.0, 0.01), mode::END);
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert_eq!(lines(&s), vec![(Vec3::new(0.0, 0.0, 1880.0), Vec3::new(10.0, 0.0, 1881.0))]);
}

#[test]
fn osnapz_on_uses_the_current_elevation_and_a_plain_pick_stays_flat() {
    let mut s = Session::new();
    survey(&mut s);
    s.execute("setvar", &serde_json::json!({ "name": "OSNAPZ", "value": 1 })).unwrap();
    s.doc_mut().unwrap().header.set_f64("ELEVATION", 5.0);
    s.cmdline("line").unwrap();
    click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
    s.input(cadcraft_engine::Input::Point(Vec2::new(20.0, 20.0))).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert_eq!(lines(&s), vec![(Vec3::new(0.0, 0.0, 5.0), Vec3::new(20.0, 20.0, 0.0))]);
    assert_eq!(s.execute("getvar", &serde_json::json!({ "name": "OSNAPZ" })).unwrap()["value"], 1);
}

#[test]
fn point_takes_a_snapped_z_and_line_a_typed_one() {
    let mut s = Session::new();
    survey(&mut s);
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(10.0, 10.01), mode::END);
    let pts: Vec<Vec3> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect();
    assert!(pts.contains(&Vec3::new(10.0, 10.0, 1881.0)), "{pts:?}");
    s.cmdline("line").unwrap();
    s.cmdline("100,100,3").unwrap();
    s.cmdline("@10,0,2").unwrap();
    s.cmdline("").unwrap();
    assert!(lines(&s).contains(&(Vec3::new(100.0, 100.0, 3.0), Vec3::new(110.0, 100.0, 5.0))), "{:?}", lines(&s));
}

/// M2P between two snapped points is midway in Z too: halfway between a survey point's level
/// and a contour's elevation.
#[test]
fn m2p_between_two_snapped_points_is_midway_in_z() {
    let mut s = Session::new();
    survey(&mut s);
    s.cmdline("point").unwrap();
    s.cmdline("m2p").unwrap();
    click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
    click(&mut s, Vec2::new(10.0, 0.01), mode::END);
    let pts: Vec<Vec3> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect();
    assert!(pts.contains(&Vec3::new(5.0, 0.0, 1880.5)), "{pts:?}");
}

/// A one-off snap typed for an M2P point gives that point the Z of what it snapped to, and
/// the next plain point is back at z = 0.
#[test]
fn m2p_with_a_typed_snap_for_each_point_takes_their_levels() {
    let mut s = Session::new();
    survey(&mut s);
    s.cmdline("point").unwrap();
    s.cmdline("m2p").unwrap();
    s.cmdline("nod").unwrap();
    s.input(cadcraft_engine::Input::Point(Vec2::new(0.01, 0.0))).unwrap();
    s.cmdline("end").unwrap();
    s.input(cadcraft_engine::Input::Point(Vec2::new(10.0, 0.01))).unwrap();
    s.cmdline("point").unwrap();
    s.input(cadcraft_engine::Input::Point(Vec2::new(50.0, 50.0))).unwrap();
    let pts: Vec<Vec3> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect();
    assert!(pts.contains(&Vec3::new(5.0, 0.0, 1880.5)), "{pts:?}");
    assert!(pts.contains(&Vec3::new(50.0, 50.0, 0.0)), "{pts:?}");
}

/// A point a LISP expression gives at a point prompt keeps its Z, as a typed `x,y,z` does.
#[test]
fn a_lisp_point_keeps_its_z() {
    let mut s = Session::new();
    s.cmdline("line").unwrap();
    s.cmdline("(list 1 2 7)").unwrap();
    s.cmdline("(list 5 2)").unwrap();
    s.cmdline("").unwrap();
    assert!(lines(&s).contains(&(Vec3::new(1.0, 2.0, 7.0), Vec3::new(5.0, 2.0, 0.0))), "{:?}", lines(&s));
}

/// The Z typed or snapped to for a point a LISP routine asked for goes to that point alone: the
/// points the routine then gives in `command` have the Z of their own list (#3787).
#[test]
fn a_z_answered_to_a_routine_does_not_reach_its_next_command() {
    for code in [r#"(progn (getpoint) (command "_.POINT" '(10 20 0)))"#, r#"(progn (command "_.POINT" pause) (command "_.POINT" '(10 20 0)))"#] {
        let mut s = Session::new();
        s.cmdline(code).unwrap();
        s.cmdline("1,2,7").unwrap();
        assert_eq!(points(&s).last(), Some(&Vec3::new(10.0, 20.0, 0.0)), "typed, {code}");

        let mut s = Session::new();
        survey(&mut s);
        s.cmdline(code).unwrap();
        click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
        assert_eq!(points(&s).last(), Some(&Vec3::new(10.0, 20.0, 0.0)), "snapped, {code}");
    }
}

/// A distance has no Z of its own: after a point answered with one, a routine draws with it what
/// the same input typed draws (#3787).
#[test]
fn a_distance_after_an_answered_point_is_as_typed() {
    let mut typed = Session::new();
    for t in ["line", "0,0,0", "1,2,7", "5", ""] {
        typed.cmdline(t).unwrap();
    }
    let mut routine = Session::new();
    routine.cmdline(r#"(command "_.LINE" '(0 0 0) pause 5 "")"#).unwrap();
    routine.cmdline("1,2,7").unwrap();
    assert_eq!(lines(&typed).len(), 2);
    assert_eq!(lines(&routine), lines(&typed));
}

/// `getpoint` returns the Z typed or snapped to, and `command` gives a point list's Z to the
/// command, so a point asked for and drawn keeps its Z, even after another command (#3787).
#[test]
fn getpoint_and_command_carry_a_points_z() {
    let code = r#"(progn (setq p (getpoint)) (command "_.POINT" '(10 20 3)) (command "_.POINT" p))"#;
    let mut s = Session::new();
    s.cmdline(code).unwrap();
    s.cmdline("1,2,7").unwrap();
    assert_eq!(points(&s), vec![Vec3::new(10.0, 20.0, 3.0), Vec3::new(1.0, 2.0, 7.0)]);

    let mut s = Session::new();
    survey(&mut s);
    s.cmdline(code).unwrap();
    click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
    assert_eq!(points(&s).last(), Some(&Vec3::new(0.0, 0.0, 1880.0)));
}

/// `getdist` measures from the point `getpoint` returned to the point entered, both with their Z;
/// `initget` 64 leaves it out.
#[test]
fn getdist_measures_with_the_z_of_both_points() {
    let cases = [
        ("(getdist p)", &["3,4,7"][..], 5.0),
        ("(getdist p)", &["3,4,19"], 13.0),
        ("(progn (initget 64) (getdist p))", &["3,4,19"], 5.0),
        ("(getdist)", &["0,0,7", "3,4,7"], 5.0),
        // A relative point is level with the first one, whatever LASTPOINT is.
        ("(getdist)", &["0,0,7", "@3,4"], 5.0),
        ("(getdist p)", &["@3,4,12"], 13.0),
    ];
    for (code, typed, d) in cases {
        let mut s = Session::new();
        s.cmdline(&format!("(progn (setq p (getpoint)) (setq d {code}))")).unwrap();
        for t in ["0,0,7"].iter().chain(typed) {
            s.cmdline(t).unwrap();
        }
        match s.lisp_eval("d", false, true, Vec::new()) {
            Ok(Some(Ok(v))) => assert!((v.as_number().unwrap() - d).abs() < 1e-9, "{code} {typed:?}: {v:?}"),
            other => panic!("{code} {typed:?}: {other:?}"),
        }
    }
}

/// `@` alone answers `getdist` with LASTPOINT itself, at its own Z and not at the first point's.
#[test]
fn getdist_measures_to_lastpoint_at_its_own_z() {
    for (last, d) in [("3,4,19", 13.0), ("0,0", 7.0)] {
        for at in ["@", "@*", "*@"] {
            let mut s = Session::new();
            s.cmdline("point").unwrap();
            s.cmdline(last).unwrap();
            s.cmdline("(setq d (getdist '(0 0 7)))").unwrap();
            s.cmdline(at).unwrap();
            match s.lisp_eval("d", false, true, Vec::new()) {
                Ok(Some(Ok(v))) => assert!((v.as_number().unwrap() - d).abs() < 1e-9, "{at} at {last}: {v:?}"),
                other => panic!("{at} at {last}: {other:?}"),
            }
        }
    }
}

/// A corner LIMITS takes with Enter leaves the same LASTPOINT as the same corner typed: on the UCS
/// plane in a routine, at world Z 0 by hand.
#[test]
fn a_default_corner_is_level_with_a_typed_one() {
    let session = || {
        let mut s = Session::new();
        s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
        s.execute("limits", &serde_json::json!({ "min": [0, 0], "max": [12, 9] })).unwrap();
        s
    };
    for given in [["0,0", "12,9"], ["", ""]] {
        let mut s = session();
        let [lower, upper] = given;
        s.cmdline(&format!(r#"(progn (command "_.LIMITS" "{lower}" "{upper}") (command "_.POINT" "@1,0"))"#)).unwrap();
        assert_eq!(points(&s), vec![Vec3::new(13.0, 9.0, 5.0)], "in a routine, {given:?}");

        let mut s = session();
        for t in ["limits", lower, upper, "point", "@1,0"] {
            s.cmdline(t).unwrap();
        }
        assert_eq!(points(&s), vec![Vec3::new(13.0, 9.0, 0.0)], "by hand, {given:?}");
    }
}

/// A displacement a routine gives without a Z leaves LASTPOINT on the UCS plane, as a point without
/// one does: a line from `@` to such a point is level.
#[test]
fn a_line_from_a_displacement_without_a_z_is_level() {
    for (given, z) in [("5,0", 5.0), ("5,0,2", 7.0)] {
        let mut s = Session::new();
        s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
        s.execute("circle", &serde_json::json!({ "center": [50, 50], "radius": 1 })).unwrap();
        s.cmdline(&format!(r#"(progn (command "_.MOVE" "_L" "" "_D" "{given}") (command "_.LINE" "@" '(9 0) ""))"#)).unwrap();
        assert_eq!(lines(&s), vec![(Vec3::new(5.0, 0.0, z), Vec3::new(9.0, 0.0, 5.0))], "{given}");
    }
}

/// DIST leaves its first point as LASTPOINT with the Z it was given with, so a line from `@` starts
/// there: on the UCS plane in a routine, at the typed Z (or 0) by hand.
#[test]
fn a_line_from_the_first_point_of_dist_starts_at_its_z() {
    let session = || {
        let mut s = Session::new();
        s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
        s
    };
    let mut s = session();
    s.cmdline(r#"(progn (command "_.DIST" '(0 0) '(5 0)) (command "_.LINE" "@" '(9 0) ""))"#).unwrap();
    assert_eq!(lines(&s), vec![(Vec3::new(0.0, 0.0, 5.0), Vec3::new(9.0, 0.0, 5.0))], "in a routine");
    s.cmdline(r#"(progn (command "_.DIST" '(0 0 2) '(5 0)) (command "_.LINE" "@" '(9 0) ""))"#).unwrap();
    assert_eq!(lines(&s)[1], (Vec3::new(0.0, 0.0, 7.0), Vec3::new(9.0, 0.0, 5.0)), "a first point with a Z");

    for (first, z) in [("0,0", 0.0), ("0,0,3", 3.0)] {
        let mut s = Session::new();
        for t in ["dist", first, "5,0,8", "line", "@", "9,0", ""] {
            s.cmdline(t).unwrap();
        }
        assert_eq!(lines(&s), vec![(Vec3::new(0.0, 0.0, z), Vec3::new(9.0, 0.0, 0.0))], "by hand from {first}");
    }
}

/// In a UCS raised to z = 5, a routine sees a point's Z from the UCS plane and the drawing keeps
/// it in the world; a point given without a Z is on that plane.
#[test]
fn a_routines_points_keep_their_z_in_a_raised_ucs() {
    let z = |s: &mut Session| match s.lisp_eval("(caddr p)", false, true, Vec::new()) {
        Ok(Some(Ok(v))) => v.as_number().unwrap(),
        other => panic!("{other:?}"),
    };
    for (typed, ucs_z) in [("1,2,7", 7.0), ("1,2,-5", -5.0), ("1,2", 0.0), ("*1,2,7", 2.0), ("*1,2", -5.0)] {
        let mut s = Session::new();
        s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
        s.cmdline(r#"(progn (setq p (getpoint)) (command "_.POINT" p))"#).unwrap();
        s.cmdline(typed).unwrap();
        assert_eq!(z(&mut s), ucs_z, "{typed}");
        assert_eq!(points(&s), vec![Vec3::new(1.0, 2.0, 5.0 + ucs_z)], "{typed}");
    }
    // A relative point is level with the last one, also when that is at world z = 0.
    for (typed, at) in [("@1,0", Vec2::new(2.0, 2.0)), ("@1<0", Vec2::new(2.0, 2.0)), ("@", Vec2::new(1.0, 2.0))] {
        let mut s = Session::new();
        s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
        s.cmdline("point").unwrap();
        s.cmdline("*1,2,0").unwrap();
        s.cmdline(r#"(progn (setq p (getpoint)) (command "_.POINT" p))"#).unwrap();
        s.cmdline(typed).unwrap();
        assert_eq!(z(&mut s), -5.0, "{typed}");
        assert_eq!(points(&s).last(), Some(&at.to3(0.0)), "{typed}");
    }
    let mut s = Session::new();
    survey(&mut s);
    s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
    s.cmdline("(setq p (getpoint))").unwrap();
    click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
    assert_eq!(z(&mut s), 1875.0);
    s.cmdline("(setq p (getpoint))").unwrap();
    s.input(cadcraft_engine::Input::Point(Vec2::new(20.0, 20.0))).unwrap();
    assert_eq!(z(&mut s), 0.0, "a plain pick");
}

/// In a raised UCS the points of one routine are level, however each is given: a list, a text, a
/// typed answer or a plain pick without a Z are all on the UCS plane, so its lines are flat.
#[test]
fn a_routines_points_without_a_z_are_level_in_a_raised_ucs() {
    let raised = || {
        let mut s = Session::new();
        s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
        s
    };
    let flat = vec![(Vec3::new(0.0, 0.0, 5.0), Vec3::new(5.0, 0.0, 5.0))];
    for (code, typed) in [
        (r#"(command "_.LINE" '(0 0) "5,0" "")"#, None),
        (r#"(command "_.LINE" '(0 0) pause "")"#, Some("5,0")),
        (r#"(command "_.LINE" '(0 0) pause "")"#, Some("@5,0")),
    ] {
        let mut s = raised();
        s.cmdline(code).unwrap();
        if let Some(t) = typed {
            s.cmdline(t).unwrap();
        }
        assert_eq!(lines(&s), flat, "{code} {typed:?}");
    }
    let mut s = raised();
    s.cmdline(r#"(command "_.LINE" (getpoint) pause "")"#).unwrap();
    for x in [0.0, 5.0] {
        s.input(cadcraft_engine::Input::Point(Vec2::new(x, 0.0))).unwrap();
    }
    assert_eq!(lines(&s), flat, "plain picks");
}

/// A command a routine leaves running keeps the UCS plane for points without a Z until it ends,
/// however they are given. The next command, started by hand, has them at world Z 0 again.
#[test]
fn a_command_left_running_by_a_routine_stays_level_in_a_raised_ucs() {
    let pick = |s: &mut Session, x: f64| s.input(cadcraft_engine::Input::Point(Vec2::new(x, 0.0))).unwrap();
    let flat = (Vec3::new(0.0, 0.0, 5.0), Vec3::new(5.0, 0.0, 5.0));
    let by_hand = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0));
    for given in ["5,0", "@5,0", "a pick", "a typed point after 'ID", "Esc"] {
        let mut s = Session::new();
        s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
        s.cmdline(r#"(command "_.LINE" '(0 0))"#).unwrap();
        match given {
            "a pick" => pick(&mut s, 5.0),
            "a typed point after 'ID" => {
                for t in ["'id", "9,9", "5,0"] {
                    s.cmdline(t).unwrap();
                }
            }
            "Esc" => {
                s.cmdline("5,0").unwrap();
                s.cancel();
            }
            t => s.cmdline(t).unwrap(),
        }
        if given != "Esc" {
            s.cmdline("").unwrap();
        }
        assert!(s.running.is_none(), "{given}");
        assert_eq!(lines(&s), vec![flat], "{given}");
        for t in ["line", "0,0", "5,0", ""] {
            s.cmdline(t).unwrap();
        }
        assert_eq!(lines(&s), vec![flat, by_hand], "by hand after {given}");
    }
    // A command typed over the one the routine left takes its place, and its points are typed ones.
    let mut s = Session::new();
    s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
    s.cmdline(r#"(command "_.LINE" '(0 0))"#).unwrap();
    s.start("line").unwrap();
    for t in ["0,0", "5,0", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(lines(&s), vec![by_hand]);
}

/// A LINE started with a deferred tangent keeps the Z typed for its next point, and the
/// segment after it starts there.
#[test]
fn a_deferred_tangent_start_keeps_the_next_points_z() {
    let mut s = Session::new();
    s.cmdline("circle 0,0 2").unwrap();
    s.cmdline("zoom e").ok();
    s.cmdline("line").unwrap();
    s.cmdline("tan").unwrap();
    s.input(cadcraft_engine::Input::Point(Vec2::new(-1.4, 1.4))).unwrap();
    s.cmdline("10,10,5").unwrap();
    s.cmdline("20,10,1").unwrap();
    s.cmdline("").unwrap();
    let ls = lines(&s);
    assert_eq!(ls.len(), 2, "{ls:?}");
    assert_eq!(ls[0].0.z, 0.0, "{ls:?}");
    assert_eq!(ls[0].1, Vec3::new(10.0, 10.0, 5.0), "{ls:?}");
    assert_eq!(ls[1], (Vec3::new(10.0, 10.0, 5.0), Vec3::new(20.0, 10.0, 1.0)), "{ls:?}");
}

/// A session with the UCS origin at `0,0,5` that ran `code`.
fn raised_routine(code: &str) -> Session {
    let mut s = Session::new();
    s.execute("ucs", &serde_json::json!({ "option": "origin", "origin": [0, 0, 5] })).unwrap();
    s.cmdline(code).unwrap();
    assert!(s.running.is_none(), "{code}: {}", s.prompt_text());
    s
}

/// A LINE a routine starts with a tangent snap starts at the Z of the circle, so it touches it:
/// also with a tangent at both ends, and with a typed distance and angle. LASTPOINT is its end.
#[test]
fn a_tangent_start_lies_at_the_circles_z() {
    let drawn: Vec<_> = [
        r#"(progn (command "_.CIRCLE" '(0 0) 2) (command "_.LINE" "_tan" '(0 2) '(9 0) ""))"#,
        r#"(progn (command "_.CIRCLE" '(0 0) 2) (command "_.CIRCLE" '(10 0) 2) (command "_.LINE" "_tan" '(0 2) "_tan" '(10 2) "@5,0" ""))"#,
        r#"(progn (command "_.CIRCLE" '(0 0) 2) (command "_.LINE" "_tan" '(0 2) "@5<0" "@5,0" ""))"#,
    ]
    .iter()
    .map(|code| lines(&raised_routine(code)).iter().map(|l| (l.0.z, l.1.z)).collect::<Vec<_>>())
    .collect();
    assert_eq!(drawn, [vec![(5.0, 5.0)], vec![(5.0, 5.0); 2], vec![(5.0, 5.0); 2]]);

    // By hand too, the start is at the Z of what it snapped to.
    let mut s = Session::new();
    type_all(&mut s, &["circle", "0,0,3", "2", "line", "tan", "0,2", "10,2,4", ""]);
    assert_eq!(lines(&s).iter().map(|l| (l.0.z, l.1.z)).collect::<Vec<_>>(), [(3.0, 4.0)]);
}

/// With OSNAPZ on, a routine's snapped point is at ELEVATION above the UCS plane its other points
/// are on, so the line is flat at ELEVATION 0.
#[test]
fn osnapz_counts_from_the_ucs_plane_in_a_routine() {
    for (elevation, z) in [(0, 5.0), (2, 7.0)] {
        let s = raised_routine(&format!(
            r#"(progn (command "_.LINE" '(0 0) '(4 0) "") (setvar "OSNAPZ" 1) (setvar "ELEVATION" {elevation}) (command "_.LINE" '(9 9) "_end" '(4 0) ""))"#
        ));
        assert_eq!(lines(&s).last(), Some(&(Vec3::new(9.0, 9.0, 5.0), Vec3::new(4.0, 0.0, z))), "ELEVATION {elevation}");
    }
}

/// A PLINE or RECTANG a routine starts without a Z is at the elevation set for it, above the UCS
/// plane. A Z in the list goes before it, also when that is world Z 0.
#[test]
fn a_routines_pline_uses_elevation_above_the_ucs_plane() {
    let pline = |at: &str| level(&raised_routine(&format!(r#"(progn (setvar "ELEVATION" 2) (command "_.PLINE" '{at} '(4 0) ""))"#)));
    assert_eq!([pline("(0 0)"), pline("(0 0 1)"), pline("(0 0 -5)")], [Some(7.0), Some(6.0), Some(0.0)]);
}

#[test]
fn a_routines_rectang_uses_its_elevation_above_the_ucs_plane() {
    let rectang = |at: &str| level(&raised_routine(&format!(r#"(command "_.RECTANG" "_E" 2 '{at} '(4 4))"#)));
    assert_eq!([rectang("(0 0)"), rectang("(0 0 1)"), rectang("(0 0 -5)")], [Some(7.0), Some(6.0), Some(0.0)]);
}

fn points(s: &Session) -> Vec<Vec3> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect()
}

/// A center snap takes the circle's Z, though no object passes under the cursor there.
#[test]
fn a_center_snap_takes_the_circles_z() {
    let mut s = Session::new();
    s.add_entity(EntityKind::Circle(cadcraft_engine::doc::Circle { center: Vec3::new(0.0, 0.0, 5.0), radius: 10.0 })).unwrap();
    s.cmdline("zoom e").ok();
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(0.01, 0.01), mode::CEN);
    assert_eq!(points(&s), vec![Vec3::new(0.0, 0.0, 5.0)]);
}

/// An intersection of two objects at different levels takes the Z of the first one drawn,
/// whichever is on top.
#[test]
fn an_intersection_takes_the_z_of_the_first_object() {
    let mut s = Session::new();
    s.add_entity(EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(-5.0, 0.0, 0.0), b: Vec3::new(5.0, 0.0, 0.0) })).unwrap();
    s.add_entity(EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(0.0, -5.0, 3.0), b: Vec3::new(0.0, 5.0, 3.0) })).unwrap();
    s.cmdline("zoom e").ok();
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(0.01, 0.01), mode::INT);
    assert_eq!(points(&s), vec![Vec3::new(0.0, 0.0, 0.0)]);
}

/// A reference to `block` at `at`, scaled by `z_scale` in Z only.
fn reference(block: &str, at: Vec3, z_scale: f64) -> EntityKind {
    EntityKind::Insert(cadcraft_engine::doc::Insert {
        block: block.into(),
        insert: at,
        scale: Vec3::new(1.0, 1.0, z_scale),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    })
}

/// Block B: a line rising from (0,0,0) to (10,0,10) and a point at (5,5,5). Block C: B placed
/// 3 units up.
fn blocks(s: &mut Session) {
    let d = s.doc_mut().unwrap();
    let mut b = cadcraft_engine::doc::Block::new("B");
    let line = cadcraft_engine::doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 10.0) };
    b.entities.push(cadcraft_engine::doc::Entity::new(d.new_handle(), EntityKind::Line(line)));
    b.entities.push(cadcraft_engine::doc::Entity::new(d.new_handle(), EntityKind::Point(Point { p: Vec3::new(5.0, 5.0, 5.0), angle: 0.0 })));
    d.blocks.insert("B".into(), std::sync::Arc::new(b));
    let mut c = cadcraft_engine::doc::Block::new("C");
    c.entities.push(cadcraft_engine::doc::Entity::new(d.new_handle(), reference("B", Vec3::new(0.0, 0.0, 3.0), 1.0)));
    d.blocks.insert("C".into(), std::sync::Arc::new(c));
}

/// A snap on an object inside a block reference takes that object's Z, placed by the
/// reference (its insertion Z and Z scale), through nested references too.
#[test]
fn a_snap_inside_a_block_takes_the_z_of_the_object_there() {
    let mut s = Session::new();
    blocks(&mut s);
    s.add_entity(reference("B", Vec3::new(100.0, 0.0, 2.0), 2.0)).unwrap();
    s.add_entity(reference("C", Vec3::new(300.0, 0.0, 1.0), 1.0)).unwrap();
    s.cmdline("zoom e").ok();
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(110.01, 0.01), mode::END);
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(105.01, 5.01), mode::NOD);
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(310.01, 0.01), mode::END);
    assert_eq!(points(&s), vec![Vec3::new(110.0, 0.0, 22.0), Vec3::new(105.0, 5.0, 12.0), Vec3::new(310.0, 0.0, 14.0)]);
}

/// Center and quadrant snaps on an ellipse take its Z.
#[test]
fn ellipse_snaps_take_the_ellipses_z() {
    let mut s = Session::new();
    let e = cadcraft_engine::doc::Ellipse {
        center: Vec3::new(300.0, 0.0, 3.0),
        major: Vec3::new(10.0, 0.0, 0.0),
        ratio: 0.5,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    s.add_entity(EntityKind::Ellipse(e)).unwrap();
    s.cmdline("zoom e").ok();
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(300.01, 0.01), mode::CEN);
    s.cmdline("point").unwrap();
    click(&mut s, Vec2::new(310.01, 0.01), mode::QUA);
    assert_eq!(points(&s), vec![Vec3::new(300.0, 0.0, 3.0), Vec3::new(310.0, 0.0, 3.0)]);
}

#[test]
fn closing_a_line_preserves_its_first_and_last_z() {
    let mut s = Session::new();
    survey(&mut s);
    s.cmdline("line").unwrap();
    click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
    click(&mut s, Vec2::new(10.0, 0.01), mode::END);
    s.cmdline("20,10,1885").unwrap();
    s.cmdline("close").unwrap();

    let a = Vec3::new(0.0, 0.0, 1880.0);
    let b = Vec3::new(10.0, 0.0, 1881.0);
    let c = Vec3::new(20.0, 10.0, 1885.0);
    assert_eq!(lines(&s), vec![(a, b), (b, c), (c, a)]);
}

#[test]
fn undoing_a_line_segment_restores_the_previous_points_z() {
    let mut s = Session::new();
    survey(&mut s);
    s.cmdline("line").unwrap();
    click(&mut s, Vec2::new(0.01, 0.0), mode::NOD);
    click(&mut s, Vec2::new(10.0, 0.01), mode::END);
    s.cmdline("20,10,1885").unwrap();
    s.cmdline("undo").unwrap();

    let a = Vec3::new(0.0, 0.0, 1880.0);
    let b = Vec3::new(10.0, 0.0, 1881.0);
    assert_eq!(lines(&s), vec![(a, b)]);

    s.cmdline("20,20,1889").unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert_eq!(lines(&s), vec![(a, b), (b, Vec3::new(20.0, 20.0, 1889.0))]);
}

/// The height the last object drawn lies at.
fn level(s: &Session) -> Option<f64> {
    match &s.doc().unwrap().model.iter().last()?.kind {
        EntityKind::Circle(c) => Some(c.center.z),
        EntityKind::Arc(a) => Some(a.center.z),
        EntityKind::Ellipse(e) => Some(e.center.z),
        EntityKind::LwPolyline(p) => Some(p.elevation),
        EntityKind::Text(t) if t.align_pt.is_none_or(|p| p.z == t.insert.z) => Some(t.insert.z),
        _ => None,
    }
}

fn type_all(s: &mut Session, typed: &[&str]) {
    for t in typed {
        s.cmdline(t).unwrap();
    }
}

/// A flat object lies at the Z of the first point given to its command, whatever Z the later
/// points have; with no Z typed it stays at z = 0 (#1409).
#[test]
fn a_flat_object_lies_at_the_z_of_its_first_point() {
    let cases: &[&[&str]] = &[
        &["circle", "0,0,5", "3"],
        &["circle", "0,0,5", "3,0,9"],
        &["circle", "3p", "0,0,5", "4,0", "2,2"],
        &["arc", "0,0,5", "2,2", "4,0,9"],
        &["ellipse", "0,0,5", "10,0", "2"],
        &["ellipse", "a", "0,0,5", "10,0", "2", "0", "90"],
        &["ellipse", "a", "0,0,5", "10,0", "2", "0", "i", "90"],
        &["pline", "0,0,5", "10,0", "10,10,9", ""],
        &["text", "0,0,5", "2", "0", "A", ""],
        &["text", "j", "mc", "0,0,5", "2", "0", "A", ""],
    ];
    for typed in cases {
        let mut s = Session::new();
        type_all(&mut s, typed);
        assert_eq!(level(&s), Some(5.0), "{typed:?}");
        let mut s = Session::new();
        type_all(&mut s, &typed.iter().map(|t| if *t == "0,0,5" { "0,0" } else { *t }).collect::<Vec<_>>());
        assert_eq!(level(&s), Some(0.0), "{typed:?} without the Z");
    }
}

/// PLINE and RECTANG have an elevation of their own (ELEVATION, the Elevation option). A Z in the
/// first point goes before it for that object only.
#[test]
fn a_typed_z_goes_before_the_elevation_and_does_not_change_it() {
    let mut s = Session::new();
    s.doc_mut().unwrap().header.set_f64("ELEVATION", 2.0);
    type_all(&mut s, &["pline", "0,0,5", "10,0", ""]);
    assert_eq!(level(&s), Some(5.0));
    // Undone back to the start, a first point without a Z is at ELEVATION again.
    type_all(&mut s, &["pline", "0,0,5", "10,0", "u", "u", "0,0", "10,0", ""]);
    assert_eq!(level(&s), Some(2.0));
    type_all(&mut s, &["rectang", "e", "3", "0,0,5", "10,10"]);
    assert_eq!(level(&s), Some(5.0));
    type_all(&mut s, &["rectang", "0,0", "10,10"]);
    assert_eq!(level(&s), Some(3.0));
}

/// Enter at TEXT's start point continues below the last text, at that text's height.
#[test]
fn text_continued_below_stays_at_the_last_texts_level() {
    let mut s = Session::new();
    type_all(&mut s, &["text", "0,0,5", "2", "0", "A", ""]);
    type_all(&mut s, &["text", "", "B", ""]);
    assert!(s.doc().unwrap().model.iter().count() == 2 && level(&s) == Some(5.0), "{:?}", level(&s));
}

/// A tangent circle lies at the Z of its first accepted pick, whatever Z a refused pick had.
#[test]
fn a_tangent_circle_lies_at_the_z_of_its_first_pick() {
    // Nothing to touch at 50,50.
    for (typed, z) in [
        (&["circle", "t", "50,50,7", "2,0,5", "0,2,9", "1"][..], 5.0),
        (&["circle", "t", "50,50,7", "2,0", "0,2", "1"], 0.0),
        (&["circle.ttt", "50,50,7", "2,0,5", "0,2", "5,5"], 5.0),
    ] {
        let mut s = Session::new();
        type_all(&mut s, &["pline", "0,0", "10,0", "0,10", "c"]);
        type_all(&mut s, typed);
        assert_eq!(level(&s), Some(z), "{typed:?}");
        assert!(matches!(s.doc().unwrap().model.iter().last().unwrap().kind, EntityKind::Circle(_)), "{typed:?}");
    }
}

/// An arc that continues the last object lies at the height where that object ended.
#[test]
fn an_arc_continues_at_the_level_of_the_last_end() {
    for last in [&["line", "0,0,2", "10,0,5", ""][..], &["arc", "0,0,5", "5,5", "10,0"], &["pline", "0,0,5", "10,0", ""]] {
        for go_on in [&["arc", ""][..], &["arc.continue"]] {
            let mut s = Session::new();
            type_all(&mut s, last);
            type_all(&mut s, go_on);
            type_all(&mut s, &["20,10"]);
            assert_eq!((s.doc().unwrap().model.iter().count(), level(&s)), (2, Some(5.0)), "{last:?} {go_on:?}");
        }
    }
    // A polyline facing down keeps its elevation along its normal: the world height is negated.
    for go_on in [&["arc", ""][..], &["arc.continue"]] {
        let mut s = Session::new();
        type_all(&mut s, &["pline", "0,0,5", "10,0", ""]);
        let h = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.extrusion.z = -1.0).unwrap();
        type_all(&mut s, go_on);
        type_all(&mut s, &["20,10"]);
        assert_eq!((s.doc().unwrap().model.iter().count(), level(&s)), (2, Some(-5.0)), "{go_on:?}");
    }
}

/// A spline has no Z to give, so an intersection with one gives the Z of the object drawn first, as
/// between other objects: a flat spline drawn later doesn't take the line's level away.
#[test]
fn an_intersection_with_a_spline_drawn_later_keeps_the_lines_level() {
    let mut s = Session::new();
    type_all(&mut s, &["line", "0,0,7", "10,0,7", ""]);
    // It crosses the line at its middle fit point.
    let points = [Vec2::new(2.0, -4.0), Vec2::new(4.0, 0.0), Vec2::new(8.0, 1.0)];
    s.add_entity(EntityKind::Spline(Spline::from_fit_points(&points))).unwrap();
    s.cmdline("zoom e").ok();
    s.start("circle").unwrap();
    click(&mut s, Vec2::new(4.05, 0.05), mode::INT);
    type_all(&mut s, &["1"]);
    assert_eq!(level(&s), Some(7.0));
}
