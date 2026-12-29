//! A picture (an IMAGE or an OLE2FRAME) shows four corner grips and a centre grip: a corner
//! resizes it in proportion about the opposite corner, the centre moves it.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Arc, Circle, Common, Drawing, EntityKind, Image, Line, LwPolyline, RawTag, Space, Unknown};
use cadcraft_engine::geom::{PolyVertex, Polyline, Vec2, Vec3};
use cadcraft_engine::grips::stretch_grip;
use serde_json::json;

/// An image 8 wide and 4 high with its lower left corner at (10, 20): 4 x 2 pixels of 2 units.
fn image() -> EntityKind {
    EntityKind::Image(Image {
        insert: Vec3::new(10.0, 20.0, 0.0),
        u: Vec3::new(2.0, 0.0, 0.0),
        v: Vec3::new(0.0, 2.0, 0.0),
        size: Vec2::new(4.0, 2.0),
        path: "a.png".into(),
        ..Default::default()
    })
}

/// A frame from (10, 24) upper left to (18, 20) lower right: the same 8 x 4 rectangle.
fn ole() -> EntityKind {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    EntityKind::Unknown(Unknown {
        dxf_type: "OLE2FRAME".into(),
        tags: vec![tag(10, "10"), tag(20, "24"), tag(11, "18"), tag(21, "20")],
        graphics: Vec::new(),
    })
}

fn corners(k: &EntityKind) -> Vec<Vec2> {
    k.grips()
}

#[test]
fn a_picture_has_four_corner_grips_and_one_in_the_centre() {
    for k in [image(), ole()] {
        let g = corners(&k);
        assert_eq!(g.len(), 5);
        assert_eq!(g[0], Vec2::new(10.0, 20.0), "lower left");
        assert_eq!(g[1], Vec2::new(18.0, 20.0), "lower right");
        assert_eq!(g[2], Vec2::new(18.0, 24.0), "upper right");
        assert_eq!(g[3], Vec2::new(10.0, 24.0), "upper left");
        assert_eq!(g[4], Vec2::new(14.0, 22.0), "centre");
    }
}

#[test]
fn a_corner_resizes_in_proportion_about_the_opposite_corner() {
    for k in [image(), ole()] {
        // The upper right corner dragged to (26, 28): twice as far from the lower left corner.
        let big = stretch_grip(&k, 2, Vec2::new(26.0, 28.0)).unwrap();
        let g = corners(&big);
        assert_eq!(g[0], Vec2::new(10.0, 20.0), "the opposite corner stays");
        assert_eq!(g[2], Vec2::new(26.0, 28.0));
        // A drag that leaves the diagonal still keeps the shape: the pull along it counts.
        let off = stretch_grip(&k, 2, Vec2::new(26.0, 20.0)).unwrap();
        let (w, h) = (corners(&off)[1].x - corners(&off)[0].x, corners(&off)[3].y - corners(&off)[0].y);
        assert!((w / h - 2.0).abs() < 1e-9, "still twice as wide as high: {w} x {h}");
        // The lower left corner dragged: the upper right one is the one that stays.
        let small = stretch_grip(&k, 0, Vec2::new(14.0, 22.0)).unwrap();
        assert_eq!(corners(&small)[2], Vec2::new(18.0, 24.0));
        assert!((corners(&small)[1].x - corners(&small)[0].x - 4.0).abs() < 1e-9, "half as wide");
    }
}

#[test]
fn the_centre_moves_the_picture_and_a_corner_dragged_past_the_opposite_one_is_refused() {
    for k in [image(), ole()] {
        let moved = stretch_grip(&k, 4, Vec2::new(20.0, 30.0)).unwrap();
        assert_eq!(corners(&moved)[0], Vec2::new(16.0, 28.0));
        assert_eq!(corners(&moved)[2], Vec2::new(24.0, 32.0));
        assert!(stretch_grip(&k, 2, Vec2::new(10.0, 20.0)).is_none(), "onto the opposite corner");
        assert!(stretch_grip(&k, 2, Vec2::new(0.0, 10.0)).is_none(), "past it");
    }
}

#[test]
fn the_pixels_of_a_resized_image_stay_the_same_and_an_ole_object_keeps_its_data() {
    let EntityKind::Image(i) = stretch_grip(&image(), 2, Vec2::new(26.0, 28.0)).unwrap() else { panic!("an image") };
    assert_eq!(i.size, Vec2::new(4.0, 2.0), "same pixels");
    assert_eq!(i.u.x, 4.0, "each pixel twice as wide");
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    let mut u = Unknown { dxf_type: "OLE2FRAME".into(), tags: vec![tag(10, "10"), tag(20, "24"), tag(11, "18"), tag(21, "20")], graphics: vec![] };
    u.tags.push(tag(310, "80550102"));
    let EntityKind::Unknown(r) = stretch_grip(&EntityKind::Unknown(u), 2, Vec2::new(26.0, 28.0)).unwrap() else { panic!("an OLE object") };
    assert_eq!(r.tags.last().map(|t| t.value.as_str()), Some("80550102"), "data not touched");
}

#[test]
fn the_grip_command_resizes_a_picture_in_a_drawing() {
    let mut d = Drawing::new_imperial();
    let h = d.add(&Space::Model, Common::default(), ole()).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    s.execute("grip.stretch", &json!({ "handle": h.hex(), "index": 2, "to": [26, 28] })).unwrap();
    let k = s.doc().unwrap().model.iter().next().unwrap().kind.clone();
    assert_eq!(corners(&k)[2], Vec2::new(26.0, 28.0));
    assert_eq!(corners(&k)[0], Vec2::new(10.0, 20.0));
}

#[test]
fn a_connected_object_follows_where_the_picture_corner_lands() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), ole()).unwrap();
    // A line ending on the upper right corner of the frame.
    let line = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(18.0, 24.0, 0.0) }),
        )
        .unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    // Dragged off the diagonal: the picture keeps its shape, so its corner is not where the pointer is.
    s.execute("grip.stretch", &json!({ "handle": pic.hex(), "handles": [pic.hex(), line.hex()], "index": 2, "to": [26, 20] })).unwrap();
    let doc = s.doc().unwrap();
    let corner = corners(&doc.entity(pic).unwrap().kind)[2];
    let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
    assert!((l.b.xy() - corner).len() < 1e-9, "the line still ends on the corner: {:?} / {corner:?}", l.b);
}

#[test]
fn the_z_of_a_picture_grip_follows_the_picture_not_the_insertion_point_alone() {
    let mut d = Drawing::new_imperial();
    // 4 x 2 pixels, one unit each, the x axis rising by one unit of Z per unit.
    let pic = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Image(Image {
                insert: Vec3::new(0.0, 0.0, 0.0),
                u: Vec3::new(1.0, 0.0, 1.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                path: "a.png".into(),
                ..Default::default()
            }),
        )
        .unwrap();
    let line = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(5.0, 0.0, 4.0), b: Vec3::new(6.0, 1.0, 4.0) }),
        )
        .unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    // The lower right corner is at Z 4: scaling the line about it leaves the line at Z 4.
    s.execute("grip.scale", &json!({ "handles": [line.hex()], "baseHandle": pic.hex(), "index": 1, "factor": 2 })).unwrap();
    let EntityKind::Line(l) = &s.doc().unwrap().entity(line).unwrap().kind else { panic!("a line") };
    assert_eq!((l.a.z, l.b.z), (4.0, 4.0));
}

fn line_ending_at(d: &mut Drawing, b: Vec2) -> cadcraft_engine::doc::Handle {
    d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: b.to3(0.0) })).unwrap()
}

#[test]
fn a_dragged_set_of_grips_takes_the_connected_line_to_where_the_corner_lands() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), ole()).unwrap();
    let line = line_ending_at(&mut d, Vec2::new(18.0, 24.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    // The pointer is off the diagonal, so the picture's corner is not under it.
    s.execute("grip.stretch", &json!({ "grips": [[pic.hex(), 2]], "delta": [8, -4], "handles": [pic.hex(), line.hex()] })).unwrap();
    let doc = s.doc().unwrap();
    let corner = corners(&doc.entity(pic).unwrap().kind)[2];
    let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
    assert!((l.b.xy() - corner).len() < 1e-9, "the line still ends on the corner: {:?} / {corner:?}", l.b);
}

#[test]
fn a_connected_picture_that_cannot_follow_the_corner_stays_and_the_drag_goes_on() {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    // The first frame and a second one from (18, 32) to (22, 24): its lower left corner is the first one's upper right.
    let two_frames = || {
        let mut d = Drawing::new_imperial();
        let pic = d.add(&Space::Model, Common::default(), ole()).unwrap();
        let other = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Unknown(Unknown {
                    dxf_type: "OLE2FRAME".into(),
                    tags: vec![tag(10, "18"), tag(20, "32"), tag(11, "22"), tag(21, "24")],
                    graphics: Vec::new(),
                }),
            )
            .unwrap();
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        (s, pic, other)
    };
    let shapes = |s: &Session, hs: [cadcraft_engine::doc::Handle; 2]| -> Vec<Vec<Vec2>> {
        hs.iter().map(|h| corners(&s.doc().unwrap().entity(*h).unwrap().kind)).collect()
    };
    for single in [false, true] {
        let (mut s, pic, other) = two_frames();
        let before = shapes(&s, [pic, other]);
        let both = [pic.hex(), other.hex()];
        let params = if single {
            json!({ "handle": pic.hex(), "index": 2, "to": [26, 20], "handles": both })
        } else {
            json!({ "grips": [[pic.hex(), 2]], "delta": [8, -4], "handles": both })
        };
        s.execute("grip.stretch", &params).unwrap();
        let after = shapes(&s, [pic, other]);
        assert_ne!(before[0], after[0], "the dragged picture was resized (single grip: {single})");
        assert_eq!(before[1], after[1], "the connected picture that cannot follow stayed (single grip: {single})");
    }
}

#[test]
fn the_z_of_an_ole_frame_is_read_outside_application_groups() {
    let tag = |code: i32, v: &str| RawTag { code, value: v.into() };
    let mut d = Drawing::new_imperial();
    let frame = EntityKind::Unknown(Unknown {
        dxf_type: "OLE2FRAME".into(),
        tags: vec![
            tag(102, "{APP"),
            tag(30, "99"),
            tag(102, "}"),
            tag(10, "10"),
            tag(20, "24"),
            tag(30, "4"),
            tag(11, "18"),
            tag(21, "20"),
            tag(31, "4"),
        ],
        graphics: Vec::new(),
    });
    let pic = d.add(&Space::Model, Common::default(), frame).unwrap();
    let line = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::new(20.0, 0.0, 4.0), b: Vec3::new(21.0, 1.0, 4.0) }),
        )
        .unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    s.execute("grip.scale", &json!({ "handles": [line.hex()], "baseHandle": pic.hex(), "index": 1, "factor": 2 })).unwrap();
    let EntityKind::Line(l) = &s.doc().unwrap().entity(line).unwrap().kind else { panic!("a line") };
    assert_eq!((l.a.z, l.b.z), (4.0, 4.0), "scaled about a grip at the frame's own Z");
}

#[test]
fn two_hot_grips_of_one_picture_take_the_connected_line_to_the_final_corner() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), ole()).unwrap();
    let line = line_ending_at(&mut d, Vec2::new(10.0, 20.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    s.execute("grip.stretch", &json!({ "grips": [[pic.hex(), 0], [pic.hex(), 1]], "delta": [1, 0], "handles": [pic.hex(), line.hex()] })).unwrap();
    let doc = s.doc().unwrap();
    let corner = corners(&doc.entity(pic).unwrap().kind)[0];
    let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
    assert!((l.b.xy() - corner).len() < 1e-9, "the line ends on the corner the picture really has: {:?} / {corner:?}", l.b);
}

#[test]
fn a_hot_picture_that_refuses_the_drag_stops_it_for_the_connected_line_too() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
    let line = line_ending_at(&mut d, Vec2::new(10.0, 20.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let both = [pic.hex(), line.hex()];
    // The corner would reach the opposite one: the picture refuses, and the line must not go alone.
    assert!(s.execute("grip.stretch", &json!({ "grips": [[pic.hex(), 0]], "delta": [8, 4], "handles": both })).is_err());
    let EntityKind::Line(l) = &s.doc().unwrap().entity(line).unwrap().kind else { panic!("a line") };
    assert_eq!(l.b.xy(), Vec2::new(10.0, 20.0), "the line stayed");
}

#[test]
fn a_connected_picture_that_has_no_result_stays_and_the_line_moves() {
    // Each form of the command runs on a fresh drawing, so each one has a connected picture to leave alone.
    for single_grip in [false, true] {
        let mut d = Drawing::new_imperial();
        // An image from (18, 24) to (22, 32); a line ends on its lower left corner.
        let pic = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Image(Image {
                    insert: Vec3::new(18.0, 24.0, 0.0),
                    u: Vec3::new(2.0, 0.0, 0.0),
                    v: Vec3::new(0.0, 2.0, 0.0),
                    size: Vec2::new(2.0, 4.0),
                    path: "b.png".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        let line = line_ending_at(&mut d, Vec2::new(18.0, 24.0));
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let both = [line.hex(), pic.hex()];
        let picture_before = corners(&s.doc().unwrap().entity(pic).unwrap().kind);
        // The corner dragged past the opposite one: the picture has no result, so it stays and the line end moves.
        let params = if single_grip {
            json!({ "handle": line.hex(), "index": 2, "to": [26, 40], "handles": both })
        } else {
            json!({ "grips": [[line.hex(), 2]], "delta": [8, 16], "handles": both })
        };
        s.execute("grip.stretch", &params).unwrap();
        let EntityKind::Line(l) = &s.doc().unwrap().entity(line).unwrap().kind else { panic!("a line") };
        assert_eq!(l.b.xy(), Vec2::new(26.0, 40.0), "the line end moved (single grip: {single_grip})");
        assert_eq!(picture_before, corners(&s.doc().unwrap().entity(pic).unwrap().kind), "the picture stayed (single grip: {single_grip})");
    }
}

#[test]
fn a_corner_and_a_connected_centre_of_one_picture_leave_the_line_on_the_corner_the_picture_has() {
    // The picture's lower left corner is dragged while a line end sits on that corner and another line end, also
    // dragged, sits on its centre: the centre edit must not carry the corner away from the line.
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
    let on_corner = line_ending_at(&mut d, Vec2::new(10.0, 20.0));
    let on_centre = line_ending_at(&mut d, Vec2::new(14.0, 22.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let all = [pic.hex(), on_corner.hex(), on_centre.hex()];
    s.execute("grip.stretch", &json!({ "grips": [[pic.hex(), 0], [on_centre.hex(), 2]], "delta": [2, 2], "handles": all })).unwrap();
    let doc = s.doc().unwrap();
    let corner = corners(&doc.entity(pic).unwrap().kind)[0];
    let EntityKind::Line(l) = &doc.entity(on_corner).unwrap().kind else { panic!("a line") };
    assert!((l.b.xy() - corner).len() < 1e-9, "the line still ends on the corner the picture has: {:?} / {corner:?}", l.b);
}

#[test]
fn a_later_edit_of_a_connected_picture_that_moves_a_corner_off_its_line_leaves_the_picture_alone() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), ole()).unwrap();
    // Two lines end on the picture's lower left corner and on its centre.
    let corner = line_ending_at(&mut d, Vec2::new(10.0, 20.0));
    let centre = line_ending_at(&mut d, Vec2::new(14.0, 22.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let before = corners(&s.doc().unwrap().entity(pic).unwrap().kind);
    let all = [corner.hex(), centre.hex(), pic.hex()];
    // Both line ends move; the picture follows at the corner and then at the centre, which shifts the corner again.
    let moved = s.execute("grip.stretch", &json!({ "grips": [[corner.hex(), 2], [centre.hex(), 2]], "delta": [1, 0.5], "handles": all }));
    moved.unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(before, corners(&doc.entity(pic).unwrap().kind), "the corner would end off its line: the picture stayed");
    let EntityKind::Line(l) = &doc.entity(corner).unwrap().kind else { panic!("a line") };
    assert_eq!(l.b.xy(), Vec2::new(11.0, 20.5), "the line end moved");
}

#[test]
fn two_hot_grips_of_one_picture_move_it_whole() {
    // An 8 x 4 picture with its lower left corner at (10, 20); its corners 0 and 2 are (10, 20) and (18, 24).
    for (grips, delta) in [([0usize, 2], [-2.0, 4.0]), ([0, 1], [1.0, 0.0])] {
        let mut d = Drawing::new_imperial();
        let pic = d.add(&Space::Model, Common::default(), ole()).unwrap();
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let before = corners(&s.doc().unwrap().entity(pic).unwrap().kind);
        let hot: Vec<_> = grips.iter().map(|g| json!([pic.hex(), g])).collect();
        s.execute("grip.stretch", &json!({ "grips": hot, "delta": delta, "handles": [pic.hex()] })).unwrap();
        let after = corners(&s.doc().unwrap().entity(pic).unwrap().kind);
        for g in grips {
            assert!((after[g] - (before[g] + Vec2::new(delta[0], delta[1]))).len() < 1e-9, "corner {g} lands where it was sent: {after:?}");
        }
        assert!(((after[2] - after[0]).len() - (before[2] - before[0]).len()).abs() < 1e-9, "the size stays: {after:?}");
    }
}

#[test]
fn a_hot_grip_that_is_not_a_grip_of_the_picture_does_not_keep_the_picture_from_following() {
    // Picture grip 999 does not exist: the picture is not edited as a hot object, so the line pulls it along.
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
    let line = line_ending_at(&mut d, Vec2::new(10.0, 20.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let hot = json!([[line.hex(), 2], [pic.hex(), 999]]);
    s.execute("grip.stretch", &json!({ "grips": hot, "delta": [1, 0.5], "handles": [line.hex(), pic.hex()] })).unwrap();
    let doc = s.doc().unwrap();
    let corner = corners(&doc.entity(pic).unwrap().kind)[0];
    let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
    assert!((l.b.xy() - corner).len() < 1e-9, "the picture followed the line: {:?} / {corner:?}", l.b);
    assert!(corner != Vec2::new(10.0, 20.0), "the corner moved");
}

#[test]
fn a_locked_picture_that_did_not_move_takes_no_connected_line_with_it() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common { layer: "L".into(), ..Default::default() }, image()).unwrap();
    let line = line_ending_at(&mut d, Vec2::new(10.0, 20.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    let moved = s.execute("grip.stretch", &json!({ "grips": [[pic.hex(), 0]], "delta": [1, 0.5], "handles": [line.hex(), pic.hex()] }));
    assert!(moved.is_err(), "nothing could be stretched");
    let doc = s.doc().unwrap();
    let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
    assert_eq!(l.b.xy(), Vec2::new(10.0, 20.0), "the line stayed with the picture");
}

#[test]
fn two_hot_grips_at_one_point_end_on_the_corner_the_picture_has() {
    // The picture keeps its proportion, so its corner does not go where the drag says; the line end that was dragged
    // from the same point goes to that corner too and the two stay joined.
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
    let line = line_ending_at(&mut d, Vec2::new(10.0, 20.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    s.execute("grip.stretch", &json!({ "grips": [[pic.hex(), 0], [line.hex(), 2]], "delta": [3, 0], "handles": [line.hex(), pic.hex()] })).unwrap();
    let doc = s.doc().unwrap();
    let corner = corners(&doc.entity(pic).unwrap().kind)[0];
    let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
    assert!((l.b.xy() - corner).len() < 1e-9, "the line ends on the picture's corner: {:?} / {corner:?}", l.b);
    assert!(corner.x > 10.0 && corner != Vec2::new(13.0, 20.0), "the corner moved along the diagonal, not with the drag");
}

/// A file can give a frame's corners in any order; each grip stays on its own corner all the same,
/// so a connected line goes where that corner lands.
#[test]
fn a_frame_with_its_corners_in_another_order_keeps_each_grip_on_its_corner() {
    let mut frame = ole();
    let EntityKind::Unknown(u) = &mut frame else { unreachable!() };
    for (tag, v) in u.tags.iter_mut().zip(["10", "20", "18", "24"]) {
        tag.value = v.into();
    }
    assert_eq!(corners(&frame), corners(&ole()));
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), frame).unwrap();
    let line = line_ending_at(&mut d, Vec2::new(18.0, 20.0));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    s.execute("grip.stretch", &json!({ "grips": [[pic.hex(), 1]], "delta": [8, -4], "handles": [pic.hex(), line.hex()] })).unwrap();
    let doc = s.doc().unwrap();
    let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
    assert_eq!((l.b.xy(), corners(&doc.entity(pic).unwrap().kind)[1]), (Vec2::new(26.0, 16.0), Vec2::new(26.0, 16.0)));
}

/// The picture decides where a shared point goes, whichever of the hot grips there comes first:
/// also for a line that is only connected.
#[test]
fn a_connected_line_ends_on_the_picture_corner_whichever_hot_grip_comes_first() {
    for picture_first in [true, false] {
        let mut d = Drawing::new_imperial();
        let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
        let (hot, connected) = (line_ending_at(&mut d, Vec2::new(10.0, 20.0)), line_ending_at(&mut d, Vec2::new(10.0, 20.0)));
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let mut grips = vec![json!([pic.hex(), 0]), json!([hot.hex(), 2])];
        if !picture_first {
            grips.reverse();
        }
        let handles = [hot.hex(), connected.hex(), pic.hex()];
        s.execute("grip.stretch", &json!({ "grips": grips, "delta": [3, 0], "handles": handles })).unwrap();
        let doc = s.doc().unwrap();
        let corner = corners(&doc.entity(pic).unwrap().kind)[0];
        for line in [hot, connected] {
            let EntityKind::Line(l) = &doc.entity(line).unwrap().kind else { panic!("a line") };
            assert!(l.b.xy().near(corner, 1e-9), "picture first: {picture_first}: {:?} / {corner:?}", l.b);
        }
    }
}

/// The ends `a` and `b` of the line `h`.
fn ends(s: &Session, h: cadcraft_engine::doc::Handle) -> (Vec2, Vec2) {
    let EntityKind::Line(l) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("a line") };
    (l.a.xy(), l.b.xy())
}

/// The picture takes a dragged line by its middle, which moves the end of it that was dragged too:
/// a line connected to that end goes where the end is then.
#[test]
fn a_line_connected_to_one_the_picture_moves_stays_connected() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
    // The middle of this line is on the picture's lower left corner.
    let (dragged, connected) = (line_ending_at(&mut d, Vec2::new(20.0, 40.0)), line_ending_at(&mut d, Vec2::new(20.0, 40.0)));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let grips = json!([[pic.hex(), 0], [dragged.hex(), 1], [dragged.hex(), 2]]);
    s.execute("grip.stretch", &json!({ "grips": grips, "delta": [3, 0], "handles": [pic.hex(), dragged.hex(), connected.hex()] })).unwrap();
    let corner = corners(&s.doc().unwrap().entity(pic).unwrap().kind)[0];
    let (a, b) = ends(&s, dragged);
    assert!(((a + b) * 0.5).near(corner, 1e-9), "the picture took the line by its middle: {a:?} {b:?} / {corner:?}");
    assert!(ends(&s, connected).1.near(b, 1e-9), "{:?} / {b:?}", ends(&s, connected).1);
}

/// A connected line with its end on the picture and its middle on another dragged point cannot keep
/// both: moving it by the middle comes first, so its end stays on the picture's corner.
#[test]
fn a_connected_line_keeps_its_end_on_the_picture_when_its_middle_is_dragged_elsewhere() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
    let (connected, dragged) = (line_ending_at(&mut d, Vec2::new(10.0, 20.0)), line_ending_at(&mut d, Vec2::new(5.0, 10.0)));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let grips = json!([[pic.hex(), 0], [dragged.hex(), 2]]);
    s.execute("grip.stretch", &json!({ "grips": grips, "delta": [3, 0], "handles": [pic.hex(), dragged.hex(), connected.hex()] })).unwrap();
    let corner = corners(&s.doc().unwrap().entity(pic).unwrap().kind)[0];
    assert!(ends(&s, connected).1.near(corner, 1e-9), "{:?} / {corner:?}", ends(&s, connected).1);
}

fn line(d: &mut Drawing, a: Vec2, b: Vec2) -> cadcraft_engine::doc::Handle {
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: a.to3(0.0), b: b.to3(0.0) })).unwrap()
}

/// One line ends on the middle of another, and both that end and an end of the other are dragged: the other line moves
/// whole first, so its dragged end is where it was sent. No picture is needed for this.
#[test]
fn a_dragged_line_end_goes_where_it_was_sent_when_its_middle_is_connected_to_another_dragged_end() {
    for reversed in [false, true] {
        let mut d = Drawing::new_imperial();
        let carried = line(&mut d, Vec2::ZERO, Vec2::new(10.0, 0.0));
        let joined = line(&mut d, Vec2::new(5.0, 5.0), Vec2::new(5.0, 0.0));
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let mut grips = vec![json!([joined.hex(), 2]), json!([carried.hex(), 0])];
        if reversed {
            grips.reverse();
        }
        s.execute("grip.stretch", &json!({ "grips": grips, "delta": [0, -4], "handles": [carried.hex(), joined.hex()] })).unwrap();
        let (a, b) = ends(&s, carried);
        assert!(a.near(Vec2::new(0.0, -4.0), 1e-9), "reversed {reversed}: the dragged end is at {a:?}");
        assert!(ends(&s, joined).1.near((a + b) * 0.5, 1e-9), "reversed {reversed}: the lines stay joined: {a:?} {b:?}");
    }
}

#[test]
fn a_circle_carried_by_its_centre_keeps_its_radius_when_its_edge_is_dragged_along() {
    for reversed in [false, true] {
        let mut d = Drawing::new_imperial();
        let circle = d.add(&Space::Model, Common::default(), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 5.0 })).unwrap();
        let joined = line(&mut d, Vec2::new(0.0, 20.0), Vec2::ZERO);
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let mut grips = vec![json!([joined.hex(), 2]), json!([circle.hex(), 1])];
        if reversed {
            grips.reverse();
        }
        s.execute("grip.stretch", &json!({ "grips": grips, "delta": [3, 0], "handles": [circle.hex(), joined.hex()] })).unwrap();
        let EntityKind::Circle(c) = &s.doc().unwrap().entity(circle).unwrap().kind else { panic!("a circle") };
        assert!((c.radius - 5.0).abs() < 1e-9, "reversed {reversed}: radius {}", c.radius);
        assert!(ends(&s, joined).1.near(c.center.xy(), 1e-9), "reversed {reversed}: the line stays on the centre");
    }
}

/// The dragged end of a line whose middle is on the picture's corner: the end is where it was sent, and a line joined
/// to it goes there too.
#[test]
fn a_line_joined_to_a_dragged_end_stays_joined_when_the_picture_carries_that_line_by_its_middle() {
    let mut d = Drawing::new_imperial();
    let pic = d.add(&Space::Model, Common::default(), image()).unwrap();
    let (dragged, joined) = (line_ending_at(&mut d, Vec2::new(20.0, 40.0)), line_ending_at(&mut d, Vec2::new(20.0, 40.0)));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let grips = json!([[pic.hex(), 0], [dragged.hex(), 2]]);
    s.execute("grip.stretch", &json!({ "grips": grips, "delta": [3, 0], "handles": [pic.hex(), dragged.hex(), joined.hex()] })).unwrap();
    let end = ends(&s, dragged).1;
    assert!(end.near(Vec2::new(23.0, 40.0), 1e-9), "the dragged end is at {end:?}");
    assert!(ends(&s, joined).1.near(end, 1e-9), "{:?} / {end:?}", ends(&s, joined).1);
}

/// Both the middle and an end of one line are dragged: the order they were picked in does not matter.
#[test]
fn a_line_dragged_by_its_end_and_its_middle_moves_the_same_in_either_order() {
    for grips in [[2, 1], [1, 2]] {
        let mut d = Drawing::new_imperial();
        let l = line(&mut d, Vec2::ZERO, Vec2::new(10.0, 0.0));
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let hot = grips.map(|g| json!([l.hex(), g]));
        s.execute("grip.stretch", &json!({ "grips": hot, "delta": [0, -4], "handles": [l.hex()] })).unwrap();
        let (a, b) = ends(&s, l);
        assert!(a.near(Vec2::new(0.0, -4.0), 1e-9) && b.near(Vec2::new(10.0, -4.0), 1e-9), "{grips:?}: {a:?} {b:?}");
    }
}

fn polyline(path: &[Vec2]) -> LwPolyline {
    let vertices = path.iter().map(|p| PolyVertex::new(*p)).collect();
    LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false }
}

/// A connected grip can move part of its object: the middle of a polyline's segment moves both vertices of the segment.
/// A dragged vertex of it still ends where it was sent, and so does the middle.
#[test]
fn a_dragged_vertex_goes_where_it_was_sent_when_its_segment_is_connected_to_another_dragged_end() {
    for reversed in [false, true] {
        let mut d = Drawing::new_imperial();
        let path = [Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)];
        let poly = d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(polyline(&path))).unwrap();
        let joined = line(&mut d, Vec2::new(5.0, 5.0), Vec2::new(5.0, 0.0));
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let mut grips = vec![json!([joined.hex(), 2]), json!([poly.hex(), 0])];
        if reversed {
            grips.reverse();
        }
        s.execute("grip.stretch", &json!({ "grips": grips, "delta": [0, -4], "handles": [poly.hex(), joined.hex()] })).unwrap();
        let g = s.doc().unwrap().entity(poly).unwrap().kind.grips();
        for to in [Vec2::new(0.0, -4.0), Vec2::new(5.0, -4.0), Vec2::new(10.0, -4.0), path[2]] {
            assert!(g.iter().any(|g| g.near(to, 1e-9)), "reversed {reversed}: no grip at {to:?}: {g:?}");
        }
        assert!(ends(&s, joined).1.near(Vec2::new(5.0, -4.0), 1e-9), "reversed {reversed}");
    }
}

/// Two dragged pictures share a corner, and the first one lands exactly where the drag says: it still decides for a
/// dragged line as it does for a connected one.
#[test]
fn the_first_picture_decides_also_when_it_lands_where_the_drag_says() {
    let mut d = Drawing::new_imperial();
    let first = d.add(&Space::Model, Common::default(), image()).unwrap();
    let mut tall = image();
    let EntityKind::Image(i) = &mut tall else { unreachable!() };
    i.size = Vec2::new(2.0, 4.0);
    let second = d.add(&Space::Model, Common::default(), tall).unwrap();
    let (dragged, connected) = (line_ending_at(&mut d, Vec2::new(10.0, 20.0)), line_ending_at(&mut d, Vec2::new(10.0, 20.0)));
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let grips = json!([[first.hex(), 0], [second.hex(), 0], [dragged.hex(), 2]]);
    let handles = [first, second, dragged, connected].map(|h| h.hex());
    s.execute("grip.stretch", &json!({ "grips": grips, "delta": [2, 1], "handles": handles })).unwrap();
    let doc = s.doc().unwrap();
    let at = |h| corners(&doc.entity(h).unwrap().kind)[0];
    assert!(at(first).near(Vec2::new(12.0, 21.0), 1e-9) && !at(second).near(at(first), 0.1), "{:?} {:?}", at(first), at(second));
    for h in [dragged, connected] {
        assert!(ends(&s, h).1.near(at(first), 1e-9), "{:?}", ends(&s, h).1);
    }
}

/// The drag brings a segment's end onto the next vertex, so the segment after it has no length and no middle grip any more.
/// The dragged vertex still ends where it was sent.
#[test]
fn a_dragged_vertex_goes_where_it_was_sent_when_the_next_segment_collapses() {
    for grips in [[1, 0], [0, 1]] {
        let mut d = Drawing::new_imperial();
        let path = [Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)];
        let poly = d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(polyline(&path))).unwrap();
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let hot = grips.map(|g| json!([poly.hex(), g]));
        s.execute("grip.stretch", &json!({ "grips": hot, "delta": [0, 10], "handles": [poly.hex()] })).unwrap();
        let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(poly).unwrap().kind else { panic!("a polyline") };
        assert!(p.vertices[0].p.near(Vec2::new(0.0, 10.0), 1e-9), "{grips:?}: {:?}", p.vertices);
    }
}

/// One picture lands exactly where the drag says with a line's end on its corner, and another one takes the line by its
/// middle to a different place: the end still finishes on the first picture's corner.
#[test]
fn a_line_end_stays_on_its_picture_when_another_picture_takes_the_middle() {
    for reversed in [false, true] {
        let mut d = Drawing::new_imperial();
        let l = line(&mut d, Vec2::ZERO, Vec2::new(10.0, 0.0));
        let mut picture = |x: f64, size: Vec2| {
            let mut k = image();
            let EntityKind::Image(i) = &mut k else { unreachable!() };
            (i.insert, i.size) = (Vec3::new(x, 0.0, 0.0), size);
            d.add(&Space::Model, Common::default(), k).unwrap()
        };
        let (square, wide) = (picture(10.0, Vec2::new(2.0, 2.0)), picture(5.0, Vec2::new(2.0, 1.0)));
        let mut s = Session::empty();
        s.open_drawing(d, "p.dxf", None);
        let mut grips = vec![json!([square.hex(), 0]), json!([wide.hex(), 0]), json!([l.hex(), 1]), json!([l.hex(), 2])];
        if reversed {
            grips.reverse();
        }
        let handles = [l, square, wide].map(|h| h.hex());
        s.execute("grip.stretch", &json!({ "grips": grips, "delta": [2, 2], "handles": handles })).unwrap();
        let corner = corners(&s.doc().unwrap().entity(square).unwrap().kind)[0];
        assert!(corner.near(Vec2::new(12.0, 2.0), 1e-9), "{corner:?}");
        assert!(ends(&s, l).1.near(corner, 1e-9), "reversed {reversed}: {:?} / {corner:?}", ends(&s, l).1);
    }
}

/// The polyline `p` after a drag of its grips `hot` by `delta`.
fn dragged(p: &LwPolyline, hot: &[usize], delta: Vec2) -> LwPolyline {
    let mut d = Drawing::new_imperial();
    let h = d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p.clone())).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let grips: Vec<_> = hot.iter().map(|g| json!([h.hex(), g])).collect();
    s.execute("grip.stretch", &json!({ "grips": grips, "delta": delta, "handles": [h.hex()] })).unwrap();
    let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("a polyline") };
    p.clone()
}

/// Each dragged grip of a polyline takes its vertices from where they were before the drag, once, also when the drag
/// brings two vertices together for a moment or for good, in whichever order the grips were picked.
#[test]
fn the_dragged_grips_of_a_polyline_each_take_their_own_vertices_once() {
    let v = Vec2::new;
    let corner = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0)];
    let peak = [v(20.0, 0.0), v(10.0, 30.0), v(30.0, 30.0)];
    let square = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)];
    // The path, whether it is closed, the hot grips, the drag and the vertices that go along.
    let cases: [(&[Vec2], bool, [usize; 2], Vec2, &[usize]); 6] = [
        // The first segment lands on the last vertex, which is dragged as well.
        (&corner, false, [4, 1], v(0.0, 10.0), &[0, 1, 2]),
        (&peak, false, [3, 4], v(20.0, 0.0), &[1, 2]),
        // The middles of two neighbouring segments share a vertex.
        (&corner, false, [1, 3], v(3.0, 4.0), &[0, 1, 2]),
        // Two neighbouring vertices, dragged by exactly the segment between them.
        (&corner, false, [0, 2], v(10.0, 0.0), &[0, 1]),
        (&corner, false, [2, 4], v(0.0, 10.0), &[1, 2]),
        // The closing segment and the vertex before it.
        (&square, true, [7, 4], v(0.0, -10.0), &[0, 2, 3]),
    ];
    for (path, closed, hot, delta, along) in cases {
        for hot in [hot, [hot[1], hot[0]]] {
            let p = dragged(&LwPolyline { closed, ..polyline(path) }, &hot, delta);
            for (i, was) in path.iter().enumerate() {
                let to = if along.contains(&i) { *was + delta } else { *was };
                assert!(p.vertices[i].p.near(to, 1e-9), "{path:?} {hot:?}: vertex {i} at {:?}, not {to:?}", p.vertices[i].p);
            }
        }
    }
}

/// The middle of an arc segment is shaped last, between the ends as the drag leaves them.
#[test]
fn a_dragged_arc_middle_ends_where_it_was_sent_when_an_end_of_the_arc_is_dragged_too() {
    let mut p = polyline(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(20.0, 5.0)]);
    p.vertices[0].bulge = 0.5;
    let middle = EntityKind::LwPolyline(p.clone()).grips()[1];
    // Square to the chord, so that the arc's middle alone would land on its point as well.
    let delta = Vec2::new(0.0, -2.0);
    // The arc's own end, and the next segment, which takes that end along.
    for end in [2, 3] {
        for hot in [[1, end], [end, 1]] {
            let k = EntityKind::LwPolyline(dragged(&p, &hot, delta));
            assert!(k.grips()[2].near(Vec2::new(10.0, 0.0) + delta, 1e-9), "{hot:?}: {:?}", k.grips());
            let EntityKind::LwPolyline(q) = &k else { unreachable!() };
            let arc = Polyline { vertices: q.vertices[..2].to_vec(), closed: false }.segments()[0];
            assert!(arc.closest(middle + delta).near(middle + delta, 1e-9), "{hot:?}: the arc misses {:?}", middle + delta);
        }
    }
}

/// A copy is made of an object only when one of its grips could move. Here an arc's start is dragged and its middle is
/// connected to a dragged line, and each of the two moves would make the arc straight.
#[test]
fn an_object_that_refuses_every_move_is_not_copied() {
    let mut d = Drawing::new_imperial();
    let half = Arc { center: Vec3::ZERO, radius: 10.0, start: 0.0, end: std::f64::consts::PI };
    let arc = d.add(&Space::Model, Common::default(), EntityKind::Arc(half)).unwrap();
    let middle = d.entity(arc).unwrap().kind.grips()[1];
    let l = line(&mut d, Vec2::new(5.0, 30.0), middle);
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    let drag = json!({ "grips": [[arc.hex(), 0], [l.hex(), 2]], "delta": [-30, -10], "handles": [arc.hex(), l.hex()], "copy": true });
    let r = s.execute("grip.stretch", &drag).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(1), "only the line has a copy: {r}");
}

/// A picture decides where the end of a polyline's arc goes: the arc's middle, dragged as well, is shaped after that.
/// The end lands on the next vertex, and a line joined to the middle of a dragged segment further on still finds it.
#[test]
fn a_picture_that_takes_a_vertex_leaves_the_other_dragged_grips_of_the_polyline_on_their_points() {
    let mut d = Drawing::new_imperial();
    let picture = d.add(&Space::Model, Common::default(), image()).unwrap();
    let (from, to) = (Vec2::new(30.0, 20.0), Vec2::new(40.0, 30.0));
    let far = from.lerp(to, 0.5);
    let mut p = polyline(&[Vec2::new(0.0, 20.0), Vec2::new(10.0, 20.0), Vec2::new(12.0, 21.0), from, to]);
    p.vertices[0].bulge = 0.5;
    let middle = EntityKind::LwPolyline(p.clone()).grips()[1];
    let poly = d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(p)).unwrap();
    let joined = line_ending_at(&mut d, far);
    let mut s = Session::empty();
    s.open_drawing(d, "p.dxf", None);
    // Off the picture's diagonal: its corner lands on (12, 21).
    let delta = Vec2::new(1.0, 3.0);
    let grips = json!([[picture.hex(), 0], [poly.hex(), 1], [poly.hex(), 2], [poly.hex(), 7]]);
    let handles = [picture, poly, joined].map(|h| h.hex());
    s.execute("grip.stretch", &json!({ "grips": grips, "delta": delta, "handles": handles })).unwrap();
    let doc = s.doc().unwrap();
    let corner = corners(&doc.entity(picture).unwrap().kind)[0];
    let EntityKind::LwPolyline(q) = &doc.entity(poly).unwrap().kind else { panic!("a polyline") };
    assert!(q.vertices[1].p.near(corner, 1e-9) && corner.near(q.vertices[2].p, 1e-9), "{corner:?} {:?}", q.vertices);
    let arc = Polyline { vertices: q.vertices[..2].to_vec(), closed: false }.segments()[0];
    assert!(arc.closest(middle + delta).near(middle + delta, 1e-9), "the arc misses {:?}", middle + delta);
    assert!(q.vertices[3].p.near(from + delta, 1e-9) && q.vertices[4].p.near(to + delta, 1e-9), "{:?}", q.vertices);
    assert!(ends(&s, joined).1.near(far + delta, 1e-9), "{:?}", ends(&s, joined).1);
}
