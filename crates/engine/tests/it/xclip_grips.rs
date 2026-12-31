//! Grips of a clipped block reference: one per boundary vertex, and the invert arrow.

use cadcraft_engine::doc::{Common, EntityKind, Handle, Insert, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::grips::{GripMode, clip_arrow};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn near(a: Vec2, b: Vec2) -> bool {
    a.near(b, 1e-9)
}

/// A session with block B (a 100-long line) and two references: R1 at the origin, R2 at (1000, 0)
/// scaled by 2 and turned a quarter turn.
fn setup() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    let r = s.execute("line", &json!({ "points": [[0, 0], [100, 0]] })).unwrap();
    let a = r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap().to_string();
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [a], "keep": "delete" })).unwrap();
    let mut insert = |at: f64, scale: f64, rot_deg: f64| {
        let kind = EntityKind::Insert(Insert {
            block: "B".into(),
            insert: Vec3::new(at, 0.0, 0.0),
            scale: Vec3::new(scale, scale, scale),
            rotation: rot_deg.to_radians(),
            ..Insert::default()
        });
        s.doc_mut().unwrap().add(&Space::Model, Common::default(), kind).unwrap()
    };
    let (r1, r2) = (insert(0.0, 1.0, 0.0), insert(1000.0, 2.0, 90.0));
    (s, r1, r2)
}

fn clip_points(s: &Session, h: Handle) -> Vec<Vec2> {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Insert(i) => i.clip.as_ref().unwrap().points.clone(),
        _ => panic!("not a reference"),
    }
}

fn inverted(s: &Session, h: Handle) -> bool {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Insert(i) => i.clip.as_ref().unwrap().inverted,
        _ => panic!("not a reference"),
    }
}

/// The boundary in drawing coordinates, as XCLIP's query gives it.
fn world(s: &mut Session, h: Handle) -> Vec<Vec2> {
    let r: Value = s.execute("xclip", &json!({ "handle": h.hex(), "option": "query" })).unwrap();
    r["clips"][0]["boundary"].as_array().unwrap().iter().map(|p| Vec2::new(p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect()
}

fn arrow(s: &Session, h: Handle) -> Option<cadcraft_engine::grips::ClipArrow> {
    let d = s.doc().unwrap();
    clip_arrow(d, d.entity(h).unwrap())
}

#[test]
fn an_unclipped_reference_has_only_its_own_grip_and_no_arrow() {
    let (s, r1, _) = setup();
    assert_eq!(s.grips_of(r1).unwrap(), vec![Vec2::ZERO]);
    assert!(arrow(&s, r1).is_none());
}

#[test]
fn a_clipped_reference_has_a_grip_per_boundary_vertex_and_an_arrow() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    let g = s.grips_of(r1).unwrap();
    let corners = [Vec2::new(20.0, -10.0), Vec2::new(70.0, -10.0), Vec2::new(70.0, 10.0), Vec2::new(20.0, 10.0)];
    assert_eq!(g.len(), 5);
    assert!(near(g[0], Vec2::ZERO));
    assert!(g[1..].iter().zip(corners).all(|(a, b)| near(*a, b)), "{g:?}");
    // The arrow: middle of the first edge, pointing out of the rectangle (down).
    let a = arrow(&s, r1).unwrap();
    assert!(near(a.at, Vec2::new(45.0, -10.0)) && near(a.out, Vec2::new(0.0, -1.0)) && !a.inverted, "{a:?}");
}

#[test]
fn an_inverted_clip_has_the_same_grips_and_the_arrow_says_inverted() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "points": [[0, 0], [50, 0], [25, 40]], "invert": true })).unwrap();
    assert_eq!(s.grips_of(r1).unwrap().len(), 4);
    let a = arrow(&s, r1).unwrap();
    assert!(a.inverted && near(a.at, Vec2::new(25.0, 0.0)) && near(a.out, Vec2::new(0.0, -1.0)), "{a:?}");
}

#[test]
fn a_clip_that_is_off_shows_no_boundary_grips() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    s.execute("xclip", &json!({ "handle": r1.hex(), "option": "off" })).unwrap();
    assert_eq!(s.grips_of(r1).unwrap().len(), 1);
    assert!(arrow(&s, r1).is_none());
}

#[test]
fn dragging_a_rectangle_corner_keeps_a_rectangle_and_undoes() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    let before = clip_points(&s, r1);
    s.set_selection(vec![r1]);
    // Grip 3 is the upper right corner.
    s.grip_edit(r1, 3, Vec2::new(90.0, 30.0), GripMode::Stretch).unwrap();
    let w = world(&mut s, r1);
    assert!(near(w[0], Vec2::new(20.0, -10.0)) && near(w[2], Vec2::new(90.0, 30.0)), "{w:?}");
    assert!(near(w[1], Vec2::new(90.0, -10.0)) && near(w[3], Vec2::new(20.0, 30.0)), "{w:?}");
    assert_eq!(clip_points(&s, r1).len(), 2);
    s.undo().unwrap();
    assert_eq!(clip_points(&s, r1), before, "one undo step restores the boundary");
}

#[test]
fn dragging_a_polygon_vertex_moves_only_that_vertex_and_undoes() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "points": [[0, 0], [50, 0], [50, 40], [0, 40]] })).unwrap();
    let before = clip_points(&s, r1);
    s.set_selection(vec![r1]);
    s.grip_edit(r1, 3, Vec2::new(60.0, 60.0), GripMode::Stretch).unwrap();
    let after = clip_points(&s, r1);
    assert_eq!(after, vec![before[0], before[1], Vec2::new(60.0, 60.0), before[3]]);
    s.undo().unwrap();
    assert_eq!(clip_points(&s, r1), before);
}

#[test]
fn a_drag_that_makes_the_boundary_cross_itself_or_flat_is_refused() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "points": [[0, 0], [50, 0], [50, 40], [0, 40]] })).unwrap();
    let before = clip_points(&s, r1);
    s.set_selection(vec![r1]);
    // Vertex 2 (grip 3) onto the far side of vertex 0's edges: a bow tie.
    assert!(s.grip_edit(r1, 3, Vec2::new(-20.0, 0.0), GripMode::Stretch).is_err());
    assert_eq!(clip_points(&s, r1), before);
    // Vertex 1 (grip 2) up past the top edge: two edges cross at a point inside both.
    assert!(s.grip_edit(r1, 2, Vec2::new(50.0, 60.0), GripMode::Stretch).is_err());
    assert_eq!(clip_points(&s, r1), before);
    // A triangle whose dragged vertex ends on the line of the other two encloses no area.
    s.execute("xclip", &json!({ "handle": r1.hex(), "points": [[0, 0], [50, 0], [25, 40]] })).unwrap();
    let tri = clip_points(&s, r1);
    assert!(s.grip_edit(r1, 3, Vec2::new(25.0, 0.0), GripMode::Stretch).is_err());
    assert_eq!(clip_points(&s, r1), tri);
}

#[test]
fn the_invert_option_flips_the_clip_and_undoes() {
    let (mut s, r1, r2) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    assert!(!inverted(&s, r1));
    s.execute("xclip", &json!({ "handle": r1.hex(), "option": "invert" })).unwrap();
    assert!(inverted(&s, r1));
    assert!(arrow(&s, r1).unwrap().inverted);
    s.undo().unwrap();
    assert!(!inverted(&s, r1));
    s.execute("xclip", &json!({ "handle": r1.hex(), "option": "invert" })).unwrap();
    s.execute("xclip", &json!({ "handle": r1.hex(), "option": "invert" })).unwrap();
    assert!(!inverted(&s, r1), "twice is back to the start");
    // No boundary: an error, and nothing changes.
    assert!(s.execute("xclip", &json!({ "handles": [r1.hex(), r2.hex()], "option": "invert" })).is_err());
    assert!(!inverted(&s, r1));
}

#[test]
fn the_grips_and_arrow_follow_a_rotated_and_scaled_reference() {
    let (mut s, _, r2) = setup();
    // Drawing coordinates (the reference is turned and doubled): a 40 x 20 rectangle.
    s.execute("xclip", &json!({ "handle": r2.hex(), "rectangle": [[960, 20], [1000, 40]] })).unwrap();
    let w = world(&mut s, r2);
    let g = s.grips_of(r2).unwrap();
    assert_eq!(g.len(), 5);
    assert!(near(g[0], Vec2::new(1000.0, 0.0)));
    assert!(g[1..].iter().zip(&w).all(|(a, b)| near(*a, *b)), "{g:?} {w:?}");
    // The arrow sits on the first edge, pointing away from the rectangle.
    let a = arrow(&s, r2).unwrap();
    assert!(near(a.at, w[0].mid(w[1])) && (a.out.len() - 1.0).abs() < 1e-9);
    assert!(a.out.dot(w[1] - w[0]).abs() < 1e-9);
    let centre = (w[0] + w[2]) * 0.5;
    assert!(a.out.dot(a.at - centre) > 0.0);
    // Dragging a grip in drawing coordinates puts that corner there, and the opposite one stays.
    s.set_selection(vec![r2]);
    let (moved, kept) = (g[2], g[4]);
    let to = moved + Vec2::new(10.0, 6.0);
    s.grip_edit(r2, 2, to, GripMode::Stretch).unwrap();
    let w2 = world(&mut s, r2);
    assert!(w2.iter().any(|p| near(*p, to)) && w2.iter().any(|p| near(*p, kept)), "{w2:?}");
    assert_eq!(clip_points(&s, r2).len(), 2);
}

#[test]
fn a_polygon_vertex_dragged_on_a_rotated_and_scaled_reference_lands_where_it_is_dropped() {
    let (mut s, _, r2) = setup();
    s.execute("xclip", &json!({ "handle": r2.hex(), "points": [[960, 20], [1000, 20], [1000, 40]] })).unwrap();
    let w = world(&mut s, r2);
    let g = s.grips_of(r2).unwrap();
    assert_eq!(g.len(), 4);
    assert!(g[1..].iter().zip(&w).all(|(a, b)| near(*a, *b)), "{g:?} {w:?}");
    s.set_selection(vec![r2]);
    let to = Vec2::new(1005.0, 77.0);
    s.grip_edit(r2, 2, to, GripMode::Stretch).unwrap();
    let w2 = world(&mut s, r2);
    assert!(near(w2[0], w[0]) && near(w2[1], to) && near(w2[2], w[2]), "{w2:?}");
    // The arrow is on the first edge of the new outline.
    assert!(near(arrow(&s, r2).unwrap().at, w2[0].mid(w2[1])));
}

#[test]
fn an_annotative_reference_has_no_boundary_grips_or_arrow() {
    let (mut s, _, _) = setup();
    let r = s.execute("line", &json!({ "points": [[0, 0], [100, 0]] })).unwrap();
    let l = r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap().to_string();
    // The reference of an annotative block is annotative.
    s.execute("block", &json!({ "name": "A", "base": [0, 0], "handles": [l], "annotative": true })).unwrap();
    let a = s.doc().unwrap().model.last().unwrap().handle;
    assert!(cadcraft_engine::doc::is_annotative(s.doc().unwrap().entity(a).unwrap()), "the reference must be annotative");
    s.execute("xclip", &json!({ "handle": a.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    assert_eq!(s.grips_of(a).unwrap().len(), 1);
    assert!(arrow(&s, a).is_none());
}

/// The way the canvas drags a grip: GRIP starts on it, the next point places it.
#[test]
fn a_boundary_grip_starts_and_ends_an_interactive_grip_edit() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    s.set_selection(vec![r1]);
    let before = clip_points(&s, r1);
    s.start_grip_edit(&[(r1, 3)]).unwrap();
    s.input(Input::Point(Vec2::new(90.0, 30.0))).unwrap();
    assert!(s.running.is_none());
    let w = world(&mut s, r1);
    assert!(near(w[2], Vec2::new(90.0, 30.0)) && near(w[0], Vec2::new(20.0, -10.0)), "{w:?}");
    s.undo().unwrap();
    assert_eq!(clip_points(&s, r1), before);
    // The other modes take the grip as their base point too.
    s.start_grip_edit(&[(r1, 3)]).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.current_prompt().unwrap().message.contains("** MOVE **"));
}

#[test]
fn a_boundary_that_crosses_itself_elsewhere_can_still_be_edited_at_a_clean_vertex() {
    let (mut s, r1, _) = setup();
    // A bow tie: edges (0,0)-(40,40) and (40,0)-(0,40) cross; vertices 0..3.
    s.execute("xclip", &json!({ "handle": r1.hex(), "points": [[0, 0], [40, 40], [40, 0], [0, 40], [-30, 20]] })).unwrap();
    s.set_selection(vec![r1]);
    // Vertex 4 (grip 5) has two clean edges, whatever crosses elsewhere.
    s.grip_edit(r1, 5, Vec2::new(-40.0, 20.0), GripMode::Stretch).unwrap();
    assert_eq!(clip_points(&s, r1)[4], Vec2::new(-40.0, 20.0));
}

/// Two hot corners of one rectangle move together against the rectangle as it is now, not one
/// after the other (the first edit would otherwise swap which corner is which).
#[test]
fn two_hot_corners_of_one_rectangle_move_together() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    s.set_selection(vec![r1]);
    // Grips 1 and 3 are the lower left and upper right corners: the whole rectangle moves.
    s.execute("grip.stretch", &json!({ "grips": [[r1.hex(), 1], [r1.hex(), 3]], "delta": [100, 0] })).unwrap();
    let w = world(&mut s, r1);
    assert!(near(w[0], Vec2::new(120.0, -10.0)) && near(w[2], Vec2::new(170.0, 10.0)), "{w:?}");
    s.undo().unwrap();
    // Two corners on one side: that side moves, the other stays.
    s.execute("grip.stretch", &json!({ "grips": [[r1.hex(), 3], [r1.hex(), 4]], "delta": [0, 30] })).unwrap();
    let w = world(&mut s, r1);
    assert!(near(w[0], Vec2::new(20.0, -10.0)) && near(w[2], Vec2::new(70.0, 40.0)), "{w:?}");
}

/// A dragged corner of the boundary ends where it was sent, also when a line dragged with it takes
/// the reference itself along.
#[test]
fn a_hot_corner_ends_where_it_was_sent_when_its_reference_moves_too() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    let r = s.execute("line", &json!({ "points": [[-50, 0], [0, 0]] })).unwrap();
    let line = r["handles"][0].as_str().unwrap().to_string();
    let grips = json!([[r1.hex(), 3], [line, 2]]);
    s.execute("grip.stretch", &json!({ "grips": grips, "delta": [5, 7], "handles": [r1.hex(), line] })).unwrap();
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(r1).unwrap().kind else { panic!("not a reference") };
    assert!(near(i.insert.xy(), Vec2::new(5.0, 7.0)), "{:?}", i.insert);
    let w = world(&mut s, r1);
    assert!(near(w[2], Vec2::new(75.0, 17.0)), "{w:?}");
}

/// A boundary of many vertices still takes a one-vertex edit: only the edges at that vertex are
/// checked, which is linear, so the cap on the all-edges check does not apply.
#[test]
fn a_big_boundary_refuses_a_crossing_drag_of_one_vertex() {
    let (mut s, r1, _) = setup();
    // 600 points on a circle of radius 40 around (50, 0).
    let pts: Vec<[f64; 2]> = (0..600)
        .map(|k| {
            let a = k as f64 / 600.0 * std::f64::consts::TAU;
            [50.0 + 40.0 * a.cos(), 40.0 * a.sin()]
        })
        .collect();
    s.execute("xclip", &json!({ "handle": r1.hex(), "points": pts })).unwrap();
    let before = clip_points(&s, r1);
    assert_eq!(before.len(), 600);
    s.set_selection(vec![r1]);
    // Vertex 0 (grip 1) across the circle, past the opposite side: its edges cross the others.
    assert!(s.grip_edit(r1, 1, Vec2::new(-100.0, 5.0), GripMode::Stretch).is_err());
    assert_eq!(clip_points(&s, r1), before);
    // Moved a little outward it is fine.
    s.grip_edit(r1, 1, Vec2::new(95.0, 0.0), GripMode::Stretch).unwrap();
}

/// A rectangle with a side XCLIP creation would refuse (the renderer ignores such a clip) is not
/// one a corner drag may leave behind.
#[test]
fn a_corner_drag_cannot_leave_a_rectangle_xclip_would_refuse() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    let before = clip_points(&s, r1);
    s.set_selection(vec![r1]);
    // The upper right corner onto the lower left corner's x: no width.
    assert!(s.grip_edit(r1, 3, Vec2::new(20.0, 30.0), GripMode::Stretch).is_err());
    // ... or within the creation tolerance of its y: no height.
    assert!(s.grip_edit(r1, 3, Vec2::new(90.0, -10.0 + 1e-13), GripMode::Stretch).is_err());
    assert_eq!(clip_points(&s, r1), before);
}

/// Far from the origin a small boundary keeps its area (a plain cross-product sum loses it).
#[test]
fn a_small_boundary_far_from_the_origin_still_has_an_arrow_and_edits() {
    let (mut s, r1, _) = setup();
    let o = 1.0e10;
    s.execute("xclip", &json!({ "handle": r1.hex(), "points": [[o, o], [o + 1.0, o], [o + 1.0, o + 1.0], [o, o + 1.0]] })).unwrap();
    let a = arrow(&s, r1).unwrap();
    assert!(near(a.out, Vec2::new(0.0, -1.0)), "{a:?}");
    s.set_selection(vec![r1]);
    s.grip_edit(r1, 3, Vec2::new(o + 2.0, o + 2.0), GripMode::Stretch).unwrap();
    let p = clip_points(&s, r1);
    assert!(p[2].near(Vec2::new(o + 2.0, o + 2.0), 1e-4), "{p:?}");
}

/// XCLIPFRAME 0 hides the boundary, and with it the grips and the arrow; 1 and 2 show them.
#[test]
fn xclipframe_zero_hides_the_boundary_grips_and_the_arrow() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    for (v, shown) in [(2, true), (1, true), (0, false), (2, true)] {
        s.execute("xclipframe", &json!({ "value": v })).unwrap();
        assert_eq!(s.grips_of(r1).unwrap().len(), if shown { 5 } else { 1 }, "XCLIPFRAME {v}");
        assert_eq!(arrow(&s, r1).is_some(), shown, "XCLIPFRAME {v}");
    }
}

/// The invert option is not a grip: it works with the frame hidden, and so does the clip itself.
#[test]
fn the_invert_option_still_works_with_the_frame_hidden() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    s.execute("xclipframe", &json!({ "value": 0 })).unwrap();
    s.execute("xclip", &json!({ "handle": r1.hex(), "option": "invert" })).unwrap();
    assert!(inverted(&s, r1));
}

/// A boundary grip index kept from before the frame was hidden (a hot grip list) acts on
/// nothing afterwards, and the reference's own grip still does.
#[test]
fn a_boundary_grip_index_is_refused_once_the_frame_is_hidden() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    s.set_selection(vec![r1]);
    let before = clip_points(&s, r1);
    s.execute("xclipframe", &json!({ "value": 0 })).unwrap();
    assert!(s.grip_edit(r1, 3, Vec2::new(90.0, 30.0), GripMode::Stretch).is_err());
    assert_eq!(clip_points(&s, r1), before);
    assert!(s.start_grip_edit(&[(r1, 3)]).is_err());
    s.grip_edit(r1, 0, Vec2::new(5.0, 5.0), GripMode::Stretch).unwrap();
    assert_eq!(clip_points(&s, r1), before);
}

/// A selected line whose end sits on a boundary corner: dragging the line's end does not drag the
/// corner (a boundary vertex is edited only when it is itself the grip dragged).
#[test]
fn a_boundary_vertex_is_not_dragged_along_by_another_objects_grip() {
    let (mut s, r1, _) = setup();
    s.execute("xclip", &json!({ "handle": r1.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
    let r = s.execute("line", &json!({ "points": [[20, -10], [20, -50]] })).unwrap();
    let l = Handle::parse_hex(r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap()).unwrap();
    let before = clip_points(&s, r1);
    s.set_selection(vec![l, r1]);
    s.grip_edit(l, 0, Vec2::new(25.0, -15.0), GripMode::Stretch).unwrap();
    assert_eq!(clip_points(&s, r1), before);
    assert!(near(s.grips_of(l).unwrap()[0], Vec2::new(25.0, -15.0)));
}
