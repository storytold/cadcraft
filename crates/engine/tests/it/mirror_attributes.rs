//! MIRROR keeps a block reference's attributes readable, over the place their mirror image takes
//! (#4395), instead of turning them upside down.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, EntityKind, HAlign, Handle, Insert, MText, MultilineAttrib, Space, VAlign, Viewport};
use cadcraft_engine::geom::{Bounds2, Mat3, Vec2};
use serde_json::{Value, json};

/// A reference at (60, 70) of a block holding attribute definition `extra` over tag MARK.
fn reference(extra: Value) -> (Session, Handle) {
    let mut s = Session::new();
    let mut def = json!({ "tag": "MARK", "default": "F2", "at": [1, 2], "height": 4 });
    def.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("attdef", &def).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("block", &json!({ "name": "LABEL", "base": [0, 0], "handles": [h.hex()], "keep": "delete" })).unwrap();
    s.execute("insert", &json!({ "name": "LABEL", "at": [60, 70] })).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    (s, h)
}

fn insert(s: &Session, h: Handle) -> Insert {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Insert(i) => i.clone(),
        k => panic!("not a reference: {k:?}"),
    }
}

/// The copy MIRROR makes of `h` about the line from (100, 0) to `p2`.
fn mirrored(s: &mut Session, h: Handle, p2: [f64; 2]) -> Handle {
    let r = s.execute("mirror", &json!({ "p1": [100, 0], "p2": p2, "handles": [h.hex()], "erase": false })).unwrap();
    Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap()
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// The box of the strokes the reference's attribute is drawn with.
fn ink(s: &Session, h: Handle) -> Bounds2 {
    let (d, a) = (s.doc().unwrap(), insert(s, h).attribs.remove(0));
    let strokes = match a.multiline_text() {
        Some(t) => cadcraft_render::layout_mtext_entity(d, &t).strokes,
        None => cadcraft_render::place_text_entity(d, &a.text, &a.text.value).0.strokes,
    };
    Bounds2::from_points(strokes.into_iter().flatten())
}

const JUSTIFICATIONS: [&str; 15] = ["L", "C", "R", "M", "A", "F", "TL", "TC", "TR", "ML", "MC", "MR", "BL", "BC", "BR"];

/// [`reference`] with its attribute justified by `justify`, aligned and fit text over 15 units.
fn justified(justify: &str) -> (Session, Handle) {
    let two_points = matches!(justify, "A" | "F");
    reference(if two_points { json!({ "justify": justify, "end": [16, 2] }) } else { json!({ "justify": justify }) })
}

/// About lines across the text, along it and at 45 degrees to it, the attribute covers the mirror
/// image of the source, and the same mirror takes it back.
#[test]
fn a_mirrored_attribute_reads_forward_over_its_mirror_image() {
    for (justify, p2) in JUSTIFICATIONS.iter().flat_map(|j| [[100.0, 200.0], [300.0, 0.0], [200.0, 100.0], [0.0, 100.0]].map(|p| (*j, p))) {
        let case = format!("{justify} about (100, 0) to {p2:?}");
        let (mut s, h) = justified(justify);
        let m = Mat3::mirror(Vec2::new(100.0, 0.0), Vec2::new(p2[0], p2[1]));
        let from = ink(&s, h);
        let image = Bounds2::from_points([from.min, from.max].map(|p| m.apply(p)));
        let copy = mirrored(&mut s, h, p2);
        let (t, to) = (insert(&s, copy).attribs.remove(0).text, ink(&s, copy));
        let turned = t.rotation.to_degrees();
        // Across the lines it is exact; along them the letters keep their own side bearings.
        let (off, bearing) = ([to.min - image.min, to.max - image.max].map(|v| v.rotate(-t.rotation)), from.width() * 0.05);
        assert!(off.iter().all(|v| v.y.abs() < 1e-6 && v.x.abs() < bearing), "{case}: {to:?}, its image is {image:?}");
        assert!(!(91.0..=269.0).contains(&turned), "{case}: reads upside down at {turned}");
        // DXF gives these no vertical alignment.
        if matches!(t.halign, HAlign::Aligned | HAlign::Middle | HAlign::Fit) {
            assert_eq!(t.valign, VAlign::Baseline, "{case}");
        }
        let back = mirrored(&mut s, copy, p2);
        let (was, back) = (insert(&s, h).attribs.remove(0).text, insert(&s, back).attribs.remove(0).text);
        assert_eq!((was.halign, was.valign), (back.halign, back.valign), "{case}, twice");
        assert!(was.justify_point().dist(back.justify_point()) < 1e-6, "{case}, twice: {was:?} came back as {back:?}");
        assert!(near((was.rotation - back.rotation).cos(), 1.0, 1e-9), "{case}, twice: turned to {}", back.rotation);
    }
}

/// The grip mode MIRROR places them as the command does.
#[test]
fn grip_mirror_places_attributes_as_mirror_does() {
    let (mut s, h) = justified("BL");
    let by_command = mirrored(&mut s, h, [100.0, 200.0]);
    let want = insert(&s, by_command);
    s.execute("grip.mirror", &json!({ "handles": [h.hex()], "base": [100, 0], "to": [100, 200] })).unwrap();
    assert_eq!(insert(&s, h).attribs, want.attribs);
}

/// Text drawn upside down and text stored without a height (drawn at TEXTSIZE) are turned over by
/// what they draw, not by what is stored.
#[test]
fn a_mirrored_attribute_is_placed_by_what_it_draws() {
    for (upside_down, height) in [(true, 4.0), (false, 0.0)] {
        let (mut s, h) = reference(json!({}));
        let set = |e: &mut cadcraft_engine::doc::Entity| {
            if let EntityKind::Insert(i) = &mut e.kind {
                (i.attribs[0].text.upside_down, i.attribs[0].text.height) = (upside_down, height);
            }
        };
        s.doc_mut().unwrap().modify_entity(h, set).unwrap();
        let from = ink(&s, h);
        let copy = mirrored(&mut s, h, [300.0, 0.0]);
        let to = ink(&s, copy);
        assert!(
            from.height() > 0.1 && near(to.min.y, -from.max.y, 1e-6) && near(to.max.y, -from.min.y, 1e-6),
            "{upside_down} {height}: {from:?} to {to:?}"
        );
    }
}

/// Gives the reference's attribute a multiline text.
fn make_multiline(s: &mut Session, h: Handle) {
    let at = insert(s, h).attribs[0].text.insert;
    let mtext = json!({ "insert": at, "height": 4, "width": 0, "attach": 1, "rotation": 0, "style": "Standard", "contents": "F1\\PF22" });
    let multiline = MultilineAttrib { mtext: serde_json::from_value::<MText>(mtext).unwrap(), read_as: "F2".into(), single_line: None };
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].multiline = Some(multiline);
            }
        })
        .unwrap();
}

/// About a line at 45 degrees to the text, its mirrored direction is at right angles to its own.
/// Far from the origin too, as survey coordinates are.
#[test]
fn a_mirror_at_45_degrees_to_the_text_takes_it_back_too() {
    let mirror = |s: &mut Session, h: Handle, line: [[f64; 2]; 2]| {
        let r = s.execute("mirror", &json!({ "p1": line[0], "p2": line[1], "handles": [h.hex()], "erase": false })).unwrap();
        Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap()
    };
    for (turn, multiline, far) in (0..360).step_by(15).flat_map(|t| [(t, false, 0.0), (t, true, 0.0), (t, false, 3e6), (t, true, 3e6)]) {
        let (mut s, h) = reference(json!({}));
        if multiline {
            make_multiline(&mut s, h);
        }
        s.execute("rotate", &json!({ "handles": [h.hex()], "base": [60, 70], "angle": turn })).unwrap();
        for side in [45.0, 135.0] {
            let case = format!("{turn}, {side}, multiline {multiline}, {far} away");
            let a = (f64::from(turn) + side).to_radians();
            let line = [[far, 0.0], [far + 900.0 * a.cos(), 900.0 * a.sin()]];
            let once = mirror(&mut s, h, line);
            let twice = mirror(&mut s, once, line);
            let (a, b) = (insert(&s, h).attribs.remove(0), insert(&s, twice).attribs.remove(0));
            assert_eq!((a.text.halign, a.text.valign), (b.text.halign, b.text.valign), "{case}");
            assert!(near((a.text.rotation - b.text.rotation).cos(), 1.0, 1e-9), "{case}: {} to {}", a.text.rotation, b.text.rotation);
            assert!(a.text.justify_point().dist(b.text.justify_point()) < 1e-3, "{case}");
            if multiline {
                let (a, b) = (a.multiline_text().expect("multiline"), b.multiline_text().expect("still multiline"));
                assert_eq!(a.attach, b.attach, "{case}");
                assert!(near((a.rotation - b.rotation).cos(), 1.0, 1e-9), "{case}: {} to {}", a.rotation, b.rotation);
            }
        }
    }
}

#[test]
fn a_multiline_attribute_reads_forward_too() {
    // Across the text and along it; aligned and fit text is placed by two points.
    for (justify, p2) in ["L", "A", "F"].iter().flat_map(|j| [[100.0, 200.0], [300.0, 0.0]].map(|p| (*j, p))) {
        let case = format!("{justify} about (100, 0) to {p2:?}");
        let (mut s, h) = justified(justify);
        make_multiline(&mut s, h);
        let from = ink(&s, h);
        // How far the grip is from the multiline text's insertion point.
        let grip_off = |s: &Session, h: Handle| {
            let a = insert(s, h).attribs.remove(0);
            a.text.justify_point().dist(a.multiline_text().unwrap().insert.xy())
        };
        let m = Mat3::mirror(Vec2::new(100.0, 0.0), Vec2::new(p2[0], p2[1]));
        let image = Bounds2::from_points([from.min, from.max].map(|p| m.apply(p)));
        let copy = mirrored(&mut s, h, p2);
        assert!(near(grip_off(&s, copy), grip_off(&s, h), 1e-6), "{case}: the grip is {} off", grip_off(&s, copy));
        let t = insert(&s, copy).attribs[0].multiline_text().unwrap();
        assert!(near(t.rotation.cos(), 1.0, 1e-9), "{case}: turned to {}", t.rotation);
        let to = ink(&s, copy);
        // Exact across the lines; along them the letters keep their own side bearings.
        let off = [to.min - image.min, to.max - image.max];
        assert!(off.iter().all(|v| v.y.abs() < 1e-6 && v.x.abs() < from.width() * 0.05), "{case}: {to:?}, its image is {image:?}");
    }
}

/// A paragraph's own alignment and indents override the attachment point, so they swap sides with
/// it: in a box, and in lines of different lengths without one.
#[test]
fn a_multiline_attribute_with_its_own_alignment_lands_over_its_mirror_image() {
    let cases = [
        (100.0, r"\pxql;F2"),
        (100.0, r"\pxqr;F2"),
        (100.0, r"\pxqj;F2"),
        (100.0, r"\pxqd;F2"),
        (100.0, r"\pxl10;F2"),
        (100.0, r"\pxr10,qr;F2"),
        (0.0, r"\pxql;F1\PF2222"),
        (0.0, r"\pxqr;F1\PF2222"),
    ];
    for (width, contents) in cases {
        let (mut s, h) = reference(json!({}));
        make_multiline(&mut s, h);
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    let t = &mut i.attribs[0].multiline.as_mut().unwrap().mtext;
                    (t.width, t.contents) = (width, contents.into());
                }
            })
            .unwrap();
        let from = ink(&s, h);
        let m = Mat3::mirror(Vec2::new(100.0, 0.0), Vec2::new(100.0, 200.0));
        let image = Bounds2::from_points([from.min, from.max].map(|p| m.apply(p)));
        let copy = mirrored(&mut s, h, [100.0, 200.0]);
        let to = ink(&s, copy);
        // Along the lines the letters keep their own side bearings.
        let off = [to.min - image.min, to.max - image.max];
        assert!(off.iter().all(|v| v.y.abs() < 1e-6 && v.x.abs() < 1.0), "{contents}: {to:?}, its image is {image:?}");
        let back = mirrored(&mut s, copy, [100.0, 200.0]);
        let back = ink(&s, back);
        assert!(back.min.dist(from.min) < 1e-6 && back.max.dist(from.max) < 1e-6, "{contents}, twice: {back:?} instead of {from:?}");
    }
}

#[test]
fn turning_the_reference_still_turns_its_attribute() {
    let (mut s, h) = reference(json!({}));
    s.execute("rotate", &json!({ "handles": [h.hex()], "base": [60, 70], "angle": 180 })).unwrap();
    assert!(near(insert(&s, h).attribs[0].text.rotation.to_degrees(), 180.0, 1e-6));
}

/// A reference a viewport names as its clip boundary (which a malformed file may do) is mirrored
/// with the viewport, and its attribute reads forward there as it does when it is selected.
#[test]
fn a_reference_that_is_a_viewport_s_boundary_keeps_its_attribute_readable() {
    let (mut s, h) = reference(json!({}));
    let vp =
        s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Viewport(Viewport { clip: Some(h), ..Viewport::default() })).unwrap();
    let alone = mirrored(&mut s, h, [100.0, 200.0]);
    let want = insert(&s, alone).attribs.remove(0).text;
    s.execute("mirror", &json!({ "p1": [100, 0], "p2": [100, 200], "handles": [vp.hex()], "erase": true })).unwrap();
    let got = insert(&s, h).attribs.remove(0).text;
    assert_eq!((got.halign, got.valign), (want.halign, want.valign));
    assert!(near((got.rotation - want.rotation).cos(), 1.0, 1e-9), "turned to {}", got.rotation);
    assert!(got.justify_point().dist(want.justify_point()) < 1e-6, "{got:?} instead of {want:?}");
}
