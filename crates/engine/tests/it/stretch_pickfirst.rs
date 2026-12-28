//! STRETCH with a selection made before it started (#832): which windows it stretches by.

use cadcraft_engine::doc::{Common, EntityKind, Handle, Image, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{Session, View};
use serde_json::json;

fn session(twist: f64) -> Session {
    let mut s = Session::new();
    s.viewport_px = (1000.0, 1000.0);
    s.state_mut().unwrap().set_view(View { center: Vec2::new(15.0, 2.5), height: 60.0, twist });
    s
}

fn typed(s: &mut Session, lines: &[&str]) {
    for l in lines {
        s.cmdline(l).unwrap();
    }
}

fn rect(s: &mut Session, x: f64) -> Handle {
    typed(s, &[&format!("PLINE {x},0 {},0 {},5 {x},5 C", x + 10.0, x + 10.0)]);
    s.doc().unwrap().model.last().unwrap().handle
}

fn xs(s: &Session, h: Handle) -> Vec<f64> {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| v.p.x).collect(),
        other => panic!("not a polyline: {other:?}"),
    }
}

fn window(s: &mut Session, a: Vec2, b: Vec2) {
    s.idle_click(a, false).unwrap();
    s.idle_click(b, false).unwrap();
}

/// A crossing window over the right side of the rectangle at x = 0.
fn cross_right_side(s: &mut Session) {
    window(s, Vec2::new(12.0, 6.0), Vec2::new(8.0, -1.0));
}

#[test]
fn a_command_that_replaces_the_selection_forgets_its_windows() {
    for by in ["selectsimilar", "qselect"] {
        let mut s = session(0.0);
        let (a, b) = (rect(&mut s, 0.0), rect(&mut s, 20.0));
        cross_right_side(&mut s);
        assert_eq!(s.selection(), vec![a], "{by}");
        let params = if by == "qselect" { json!({ "type": "Polyline" }) } else { json!({ "handles": [a.hex()] }) };
        s.execute(by, &params).unwrap();
        assert_eq!(s.selection().len(), 2, "{by}");
        typed(&mut s, &["STRETCH", "0,0", "5,0"]);
        assert_eq!(xs(&s, a), [5.0, 15.0, 15.0, 5.0], "{by}: the first moves whole too");
        assert_eq!(xs(&s, b), [25.0, 35.0, 35.0, 25.0], "{by}");
    }
}

/// MSPACE, PSPACE and a layout switch empty the selection; an object picked after coming back
/// moves whole.
#[test]
fn a_layout_switch_forgets_the_windows() {
    let mut s = session(0.0);
    let a = rect(&mut s, 0.0);
    cross_right_side(&mut s);
    let layout = s.doc().unwrap().layouts.first().map(|l| l.name.clone()).unwrap();
    s.execute("layout.set", &json!({ "name": layout })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.idle_click(Vec2::new(10.0, 2.0), false).unwrap();
    assert_eq!(s.selection(), vec![a]);
    typed(&mut s, &["STRETCH", "0,0", "5,0"]);
    assert_eq!(xs(&s, a), [5.0, 15.0, 15.0, 5.0]);
}

/// Zooming or panning in a layout's viewport moves no vertex: STRETCH still has the window (#5275).
/// An edit made before or after the zoom still drops it.
#[test]
fn a_zoom_in_a_viewport_keeps_the_windows_but_an_edit_drops_them() {
    let zoom = |s: &mut Session| {
        let st = s.state_mut().unwrap();
        let v = st.view();
        let to = View { center: v.center + Vec2::new(3.0, 1.0), height: v.height * 0.5, ..v };
        st.set_view_quiet(to);
        assert!((st.view().height - to.height).abs() < 1e-6, "the viewport zoomed");
    };
    // Moves the rectangle's first vertex up, as a grip does.
    let edit = |s: &mut Session, h: Handle| {
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::LwPolyline(p) = &mut e.kind {
                    p.vertices[0].p.y -= 1.0;
                }
            })
            .unwrap();
    };
    for order in ["zoom", "edit zoom", "zoom edit"] {
        let mut s = session(0.0);
        let a = rect(&mut s, 0.0);
        let layout = s.doc().unwrap().layouts.first().map(|l| l.name.clone()).unwrap();
        s.execute("layout.set", &json!({ "name": layout })).unwrap();
        let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
        s.execute("mspace", &json!({ "handle": r["viewports"][0] })).unwrap();
        s.state_mut().unwrap().set_view_quiet(View { center: Vec2::new(5.0, 2.5), height: 60.0, twist: 0.0 });
        cross_right_side(&mut s);
        assert_eq!(s.selection(), vec![a], "{order}");
        for step in order.split(' ') {
            if step == "zoom" { zoom(&mut s) } else { edit(&mut s, a) }
        }
        if order == "zoom" {
            typed(&mut s, &["STRETCH", "0,0", "5,0"]);
            assert_eq!(xs(&s, a), [0.0, 15.0, 15.0, 0.0]);
        } else {
            assert!(s.selection_windows().is_none(), "{order}");
        }
    }
}

#[test]
fn the_same_window_drawn_again_is_kept_once() {
    let mut s = session(0.0);
    let a = rect(&mut s, 0.0);
    for _ in 0..5 {
        cross_right_side(&mut s);
    }
    assert_eq!(s.selection_windows().map(|w| w.len()), Some(1));
    typed(&mut s, &["STRETCH", "0,0", "5,0"]);
    assert_eq!(xs(&s, a), [0.0, 15.0, 15.0, 0.0]);
}

/// In a twisted view the window is a rectangle on screen, turned in the drawing: the vertices
/// inside that rectangle move, not those in the box between its two corners.
#[test]
fn a_window_in_a_twisted_view_stretches_what_it_shows() {
    let twist = 45f64.to_radians();
    let mut s = session(twist);
    let a = rect(&mut s, 0.0);
    // A square on screen, drawn from right to left around the rectangle's two right-hand vertices.
    let (from, to) = (Vec2::new(9.0, 6.0).rotate(-twist), Vec2::new(2.0, 13.0).rotate(-twist));
    let bx = cadcraft_engine::geom::Bounds2::new(from, to);
    assert!(!bx.contains(Vec2::new(10.0, 0.0)) && !bx.contains(Vec2::new(10.0, 5.0)), "the box between the corners misses both");
    window(&mut s, from, to);
    assert_eq!(s.selection(), vec![a]);
    typed(&mut s, &["STRETCH", "0,0", "5,0"]);
    assert_eq!(xs(&s, a), [0.0, 15.0, 15.0, 0.0]);
}

/// A locked picture whose grip is inside its window refuses the whole edit, as in STRETCH's own
/// selection.
#[test]
fn a_locked_image_in_a_pickfirst_window_refuses_the_stretch() {
    let mut s = session(0.0);
    let a = rect(&mut s, 0.0);
    let mut common = Common::default();
    common.set_image_position_locked(true);
    let kind = EntityKind::Image(Image {
        insert: Vec3::new(9.0, 1.0, 0.0),
        u: Vec3::new(2.0, 0.0, 0.0),
        v: Vec3::new(0.0, 2.0, 0.0),
        size: Vec2::new(4.0, 2.0),
        path: "gen/locked.png".into(),
        name: "gen".into(),
        ..Image::default()
    });
    s.doc_mut().unwrap().add(&Space::Model, common, kind).unwrap();
    window(&mut s, Vec2::new(18.0, 6.0), Vec2::new(8.0, -1.0));
    assert_eq!(s.selection().len(), 2);
    typed(&mut s, &["STRETCH", "0,0"]);
    let _ = s.cmdline("5,0");
    assert_eq!(xs(&s, a), [0.0, 10.0, 10.0, 0.0], "nothing moved");
}
