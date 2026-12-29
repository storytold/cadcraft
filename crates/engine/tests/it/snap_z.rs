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
