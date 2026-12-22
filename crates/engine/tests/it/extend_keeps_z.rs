//! EXTEND keeps an object's Z, as TRIM and BREAK do (`trim_keeps_z_and_width`, `break_keeps_z`):
//! a line's Z, an arc's and an elliptical arc's centre Z, and a ray's base Z. TRIM and LENGTHEN of
//! an elliptical arc keep its centre Z too.
//!
//! The JSON form, the command line, EXTEND's preview and several picks in one command all take the
//! extended shape from `extend_kind`, so most tests here use the JSON form only.

use std::f64::consts::{FRAC_PI_2, PI};

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Arc, Common, Ellipse, Entity, EntityKind, Handle, Line, RayLine};
use cadcraft_engine::geom::Vec3;
use serde_json::json;

fn add(s: &mut Session, kind: EntityKind) -> String {
    let space = s.space();
    let d = s.doc_mut().unwrap();
    let handle = d.new_handle();
    d.space_mut(&space).unwrap().push(Entity { handle, common: Common::default(), kind });
    handle.hex()
}

fn edge(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> String {
    s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

fn kind(s: &Session, h: &str) -> EntityKind {
    s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind.clone()
}

/// The upper right quarter of an ellipse 20 by 10 about (0, 0) at Z 4: from (10, 0) to (0, 5).
fn quarter_ellipse() -> EntityKind {
    EntityKind::Ellipse(Ellipse { center: Vec3::new(0.0, 0.0, 4.0), major: Vec3::new(10.0, 0.0, 0.0), ratio: 0.5, start: 0.0, end: FRAC_PI_2 })
}

fn ellipse(s: &Session, h: &str) -> Ellipse {
    match kind(s, h) {
        EntityKind::Ellipse(e) => e,
        k => panic!("not an ellipse: {k:?}"),
    }
}

#[test]
fn extend_keeps_a_lines_z() {
    let mut s = Session::new();
    let e = edge(&mut s, [20.0, -10.0], [20.0, 10.0]);
    let h = add(&mut s, EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(10.0, 0.0, 5.0) }));
    s.execute("extend", &json!({ "handle": h, "pick": [9.0, 0.0], "edges": [e] })).unwrap();
    let EntityKind::Line(l) = kind(&s, &h) else { panic!("not a line") };
    assert!((l.b.x - 20.0).abs() < 1e-9, "not extended: {l:?}");
    assert_eq!((l.a.z, l.b.z), (5.0, 5.0), "{l:?}");
}

#[test]
fn extend_keeps_an_arcs_centre_z() {
    let mut s = Session::new();
    let e = edge(&mut s, [-20.0, -5.0], [20.0, -5.0]);
    // A quarter circle from (0, 10) to (-10, 0), run on round its circle down to y = -5.
    let h = add(&mut s, EntityKind::Arc(Arc { center: Vec3::new(0.0, 0.0, 3.0), radius: 10.0, start: FRAC_PI_2, end: PI }));
    s.execute("extend", &json!({ "handle": h, "pick": [-9.9, 0.5], "edges": [e] })).unwrap();
    let EntityKind::Arc(a) = kind(&s, &h) else { panic!("not an arc") };
    assert!(a.end > PI + 0.1, "not extended: {a:?}");
    assert_eq!(a.center.z, 3.0, "{a:?}");
}

#[test]
fn extend_keeps_an_elliptical_arcs_centre_z() {
    let mut s = Session::new();
    let e = edge(&mut s, [-5.0, -10.0], [-5.0, 10.0]);
    let h = add(&mut s, quarter_ellipse());
    s.execute("extend", &json!({ "handle": h, "pick": [0.5, 5.0], "edges": [e] })).unwrap();
    let el = ellipse(&s, &h);
    // 10 cos t = -5 at t = 120°.
    assert!((el.end - 2.0 * PI / 3.0).abs() < 1e-6, "not extended to x = -5: {el:?}");
    assert_eq!(el.center.z, 4.0, "{el:?}");
}

#[test]
fn extend_keeps_a_rays_base_z() {
    let mut s = Session::new();
    let e = edge(&mut s, [-20.0, -10.0], [-20.0, 10.0]);
    let h = add(&mut s, EntityKind::Ray(RayLine { base: Vec3::new(0.0, 0.0, 6.0), dir: Vec3::new(1.0, 0.0, 0.0) }));
    s.execute("extend", &json!({ "handle": h, "pick": [0.5, 0.0], "edges": [e] })).unwrap();
    let EntityKind::Ray(r) = kind(&s, &h) else { panic!("not a ray") };
    assert!((r.base.x + 20.0).abs() < 1e-9, "base not moved back: {r:?}");
    assert_eq!(r.base.z, 6.0, "{r:?}");
}

#[test]
fn trim_keeps_an_elliptical_arcs_centre_z() {
    let mut s = Session::new();
    let e = edge(&mut s, [5.0, -10.0], [5.0, 10.0]);
    let h = add(&mut s, quarter_ellipse());
    // Cut where 10 cos t = 5 (t = 60°); the pick is on the piece from (10, 0) to the cut.
    s.execute("trim", &json!({ "handle": h, "pick": [9.0, 2.0], "edges": [e] })).unwrap();
    let el = ellipse(&s, &h);
    assert!((el.start - PI / 3.0).abs() < 1e-6, "not trimmed at x = 5: {el:?}");
    assert_eq!(el.center.z, 4.0, "{el:?}");
}

#[test]
fn lengthen_keeps_an_elliptical_arcs_centre_z() {
    let mut s = Session::new();
    let h = add(&mut s, quarter_ellipse());
    s.execute("lengthen", &json!({ "handle": h, "pick": [0.0, 5.0], "delta": 2.0 })).unwrap();
    let el = ellipse(&s, &h);
    assert!(el.end > FRAC_PI_2 + 0.1, "not lengthened: {el:?}");
    assert_eq!(el.center.z, 4.0, "{el:?}");
}

#[test]
fn extend_carries_a_sloped_lines_z_on_along_it() {
    let mut s = Session::new();
    let e = edge(&mut s, [20.0, -10.0], [20.0, 10.0]);
    // Z rises 1 for every 10 along X, so the extended end at x = 20 is at Z 2.
    let h = add(&mut s, EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 1.0) }));
    s.execute("extend", &json!({ "handle": h, "pick": [9.0, 0.0], "edges": [e] })).unwrap();
    let EntityKind::Line(l) = kind(&s, &h) else { panic!("not a line") };
    assert!((l.b.x - 20.0).abs() < 1e-9, "not extended: {l:?}");
    assert!((l.b.z - 2.0).abs() < 1e-9 && l.a.z == 0.0, "{l:?}");
}

#[test]
fn extend_at_the_command_line_keeps_z_for_several_picks() {
    let mut s = Session::new();
    edge(&mut s, [20.0, -10.0], [20.0, 20.0]);
    let level = add(&mut s, EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(10.0, 0.0, 5.0) }));
    let sloped = add(&mut s, EntityKind::Line(Line { a: Vec3::new(0.0, 10.0, 0.0), b: Vec3::new(10.0, 10.0, 1.0) }));
    for t in ["EXTEND", "9,0", "9,10", ""] {
        s.cmdline(t).unwrap();
    }
    for (h, za, zb) in [(level, 5.0, 5.0), (sloped, 0.0, 2.0)] {
        let EntityKind::Line(l) = kind(&s, &h) else { panic!("not a line") };
        assert!((l.b.x - 20.0).abs() < 1e-9, "not extended: {l:?}");
        assert!((l.a.z - za).abs() < 1e-9 && (l.b.z - zb).abs() < 1e-9, "{l:?}");
    }
}

#[test]
fn extend_leaves_a_line_that_is_vertical_in_plan_as_it_is() {
    // Such a line is a point in plan: it has no direction to extend along, so EXTEND refuses it
    // and its Z values stay.
    let mut s = Session::new();
    let e = edge(&mut s, [20.0, -10.0], [20.0, 10.0]);
    let line = EntityKind::Line(Line { a: Vec3::new(10.0, 0.0, 1.0), b: Vec3::new(10.0, 0.0, 7.0) });
    let h = add(&mut s, line.clone());
    assert!(s.execute("extend", &json!({ "handle": h, "pick": [10.0, 0.0], "edges": [e] })).is_err());
    assert_eq!(kind(&s, &h), line);
}

#[test]
fn trim_of_a_ray_between_two_edges_keeps_the_base_z_on_both_pieces() {
    let mut s = Session::new();
    let e1 = edge(&mut s, [5.0, -10.0], [5.0, 10.0]);
    let e2 = edge(&mut s, [10.0, -10.0], [10.0, 10.0]);
    let h = add(&mut s, EntityKind::Ray(RayLine { base: Vec3::new(0.0, 0.0, 6.0), dir: Vec3::new(1.0, 0.0, 0.0) }));
    s.execute("trim", &json!({ "handle": h, "pick": [7.0, 0.0], "edges": [e1, e2] })).unwrap();
    let kinds: Vec<EntityKind> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
    let mut lines = 0;
    let mut rays = 0;
    for k in &kinds {
        match k {
            EntityKind::Line(l) if l.a.x != l.b.x => {
                lines += 1;
                assert_eq!((l.a.z, l.b.z), (6.0, 6.0), "{l:?}");
            }
            EntityKind::Ray(r) => {
                rays += 1;
                assert_eq!(r.base.z, 6.0, "{r:?}");
            }
            _ => {}
        }
    }
    assert_eq!((lines, rays), (1, 1), "pieces: {kinds:?}");
}
