//! The attributes of a block reference whose X and Y scales differ are drawn as the reference draws
//! the rest of the block, not scaled evenly by the mean of the two scales.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Space};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// The strokes of a reference to a block that holds one attribute definition, turned by `angle`.
/// A constant one is drawn by the reference with the block; another one becomes an attribute.
fn strokes(constant: bool, angle: f64, reference: &Value, sync: bool) -> Vec<Vec2> {
    let mut s = Session::new();
    let def = json!({"tag": "T", "default": "HELP", "at": [4, 3], "height": 2, "rotation": angle, "constant": constant});
    s.execute("attdef", &def).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    s.execute("insert", reference).unwrap();
    if sync {
        s.execute("attsync", &json!({"name": "B"})).unwrap();
    }
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    list.prims.iter().flat_map(|p| list.points(p).to_vec()).collect()
}

fn assert_drawn_alike(angle: f64, scale: [f64; 2], rotation: f64) {
    let reference = json!({"name": "B", "at": [100, 50], "scale": scale, "rotation": rotation});
    let expected = strokes(true, angle, &reference, false);
    assert!(expected.len() > 4, "the constant text is drawn");
    for sync in [false, true] {
        let got = strokes(false, angle, &reference, sync);
        assert_eq!(got.len(), expected.len());
        for (g, e) in got.iter().zip(&expected) {
            assert!(g.near(*e, 1e-6), "text at {angle}, scale {scale:?}, ATTSYNC {sync}: {g:?} is not {e:?}");
        }
    }
}

#[test]
fn attributes_stretch_with_their_reference() {
    for scale in [[3.0, 1.0], [1.0, 2.5]] {
        for rotation in [0.0, 25.0] {
            for angle in [0.0, 90.0, 35.0] {
                assert_drawn_alike(angle, scale, rotation);
            }
        }
    }
}

/// Mirrored, an attribute stays readable, with the size the reference draws the text at.
#[test]
fn attributes_of_a_mirrored_reference_stretch_and_stay_readable() {
    let size = |constant| {
        let pts = strokes(constant, 0.0, &json!({"name": "B", "at": [0, 0], "scale": [-3, 1]}), false);
        let xs = pts.iter().map(|p| p.x);
        let ys = pts.iter().map(|p| p.y);
        let span = |v: &mut dyn Iterator<Item = f64>| {
            let (lo, hi) = v.fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
            hi - lo
        };
        (span(&mut { xs }), span(&mut { ys }))
    };
    let (drawn, attribute) = (size(true), size(false));
    assert!((drawn.0 - attribute.0).abs() < 1e-6 && (drawn.1 - attribute.1).abs() < 1e-6, "{attribute:?} is not {drawn:?}");
}

/// A definition stored without a height, as the DXF reader gives it, is drawn in its style's: its
/// attribute is too, and stays large enough to see.
#[test]
fn an_attribute_without_a_height_stays_visible() {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::AttDef(a) = &mut e.kind else { panic!("not a definition") };
            a.text.height = 1e-9;
        })
        .unwrap();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [h.hex()], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [0, 0], "scale": [1, 2.5]})).unwrap();
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    let top = list.prims.iter().flat_map(|p| list.points(p)).map(|p| p.y).fold(0.0, f64::max);
    assert!(top > 0.01, "drawn {top} high");
}

fn last(s: &Session) -> String {
    s.doc().unwrap().model.iter().last().unwrap().handle.hex()
}

/// The strokes of the drawing.
fn drawn(s: &Session) -> Vec<Vec2> {
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    list.prims.iter().flat_map(|p| list.points(p).to_vec()).collect()
}

fn size(pts: &[Vec2]) -> Vec2 {
    let b = cadcraft_geom::Bounds2::from_points(pts.iter().copied());
    b.max - b.min
}

/// A 1 x 2 array of `make`'s object, mirrored about a line at `angle` and then stretched.
fn mirrored_stretched_array(angle: f64, make: &dyn Fn(&mut Session)) -> (Session, String) {
    let mut s = Session::new();
    make(&mut s);
    let h = last(&s);
    let array = json!({"handles": [h], "rows": 1, "cols": 2, "colSpacing": 30, "rowSpacing": 30, "base": [0, 0], "associative": true});
    s.execute("arrayrect", &array).unwrap();
    let (h, to) = (last(&s), Vec2::from_angle(angle.to_radians()));
    s.execute("mirror", &json!({"handles": [h], "p1": [0, 0], "p2": [to.x, to.y], "erase": true})).unwrap();
    let h = last(&s);
    s.execute("scale", &json!({"handles": [h], "x": 3, "y": 1, "base": [0, 0]})).unwrap();
    (s, h)
}

fn text(s: &mut Session) {
    s.execute("text", &json!({"at": [1, 1], "height": 2, "rotation": 20, "text": "HELP"})).unwrap();
}

fn tagged(s: &mut Session) {
    s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [1, 1], "height": 2, "rotation": 20})).unwrap();
    let h = last(s);
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [h], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [0, 0]})).unwrap();
}

#[test]
fn closing_a_mirrored_stretched_arrays_source_unedited_changes_nothing() {
    for angle in [45.0, 90.0] {
        for make in [&text as &dyn Fn(&mut Session), &tagged] {
            let (mut s, h) = mirrored_stretched_array(angle, make);
            let before = drawn(&s);
            for _ in 0..2 {
                s.execute("arrayedit", &json!({"handle": h, "source": {}})).unwrap();
                s.execute("arrayclose", &json!({"save": true})).unwrap();
            }
            let after = drawn(&s);
            assert_eq!(after.len(), before.len());
            for (a, b) in after.iter().zip(&before) {
                assert!(a.near(*b, 1e-6), "mirrored about {angle}: {a:?} is not {b:?}");
            }
        }
    }
}

/// The array draws the replacement mirrored, at the size the text has in the drawing.
#[test]
fn a_replacement_in_a_mirrored_stretched_array_keeps_its_size() {
    let replacement = json!({"at": [200, 200], "height": 2, "text": "HELP"});
    let mut alone = Session::new();
    alone.execute("text", &replacement).unwrap();
    let own = size(&drawn(&alone));

    let (mut s, h) = mirrored_stretched_array(45.0, &text);
    s.execute("text", &replacement).unwrap();
    let t = last(&s);
    let replace = json!({"handles": [t], "base": [200, 200], "items": [[0, 0, 0]]});
    s.execute("arrayedit", &json!({"handle": h, "cols": 1})).unwrap();
    s.execute("arrayedit", &json!({"handle": h, "replace": replace})).unwrap();
    s.execute("erase", &json!({"handles": [t]})).unwrap();
    let shown = size(&drawn(&s));
    // Mirrored about the diagonal's stretch, a horizontal text can stand on end.
    let sides = |v: Vec2| (v.x.min(v.y), v.x.max(v.y));
    let (own, shown) = (sides(own), sides(shown));
    assert!((own.0 - shown.0).abs() < 1e-6 && (own.1 - shown.1).abs() < 1e-6, "{shown:?} is not {own:?}");
}

/// A definition without a height is drawn in its style's, and the reference's scales apply to that.
#[test]
fn an_attribute_without_a_height_takes_its_references_scales() {
    let pts = |constant: bool, sync: bool| {
        let mut s = Session::new();
        s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2, "constant": constant})).unwrap();
        let h = s.doc().unwrap().model.iter().last().unwrap().handle;
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::AttDef(a) = &mut e.kind else { panic!("not a definition") };
                a.text.height = 1e-9;
            })
            .unwrap();
        s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [h.hex()], "keep": "delete"})).unwrap();
        s.execute("insert", &json!({"name": "B", "at": [0, 0], "scale": [1, 0.5]})).unwrap();
        if sync {
            s.execute("attsync", &json!({"name": "B"})).unwrap();
        }
        size(&drawn(&s))
    };
    let expected = pts(true, false);
    for sync in [false, true] {
        assert!(pts(false, sync).near(expected, 1e-6), "ATTSYNC {sync}: {:?} is not {expected:?}", pts(false, sync));
    }
}

/// A reference to a block with an attribute at an angle.
fn tagged_reference(scale: &Value, rotation: f64, multiline: bool) -> Session {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [4, 3], "height": 2, "rotation": 35})).unwrap();
    if multiline {
        let d = s.doc_mut().unwrap();
        let h = d.model.iter().last().unwrap().handle;
        d.modify_entity(h, |e| {
            let EntityKind::AttDef(a) = &mut e.kind else { panic!("not a definition") };
            let text = json!({"insert": [4, 3, 0], "height": 2.0, "contents": "HELP", "rotation": 0.6});
            a.multiline = Some(serde_json::from_value(json!({"mtext": text, "readAs": "HELP"})).unwrap());
        })
        .unwrap();
    }
    let h = last(&s);
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [h], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [5, 5], "scale": scale, "rotation": rotation})).unwrap();
    s
}

fn assert_like_a_new_reference(s: &Session, scale: &Value, rotation: f64, case: &str) {
    let (got, expected) = (drawn(s), drawn(&tagged_reference(scale, rotation, false)));
    assert!(!expected.is_empty() && got.len() == expected.len());
    for (a, b) in got.iter().zip(&expected) {
        assert!(a.near(*b, 1e-6), "{case}: {a:?} is not {b:?}");
    }
}

#[test]
fn scale_in_properties_evens_out_the_attributes() {
    for (scale, rotation, multiline) in
        [([-3, 1], 30.0, false), ([3, 1], 25.0, false), ([3, 1], 25.0, true), ([3, -1], 90.0, false), ([3, -1], 30.0, false)]
    {
        let mut s = tagged_reference(&json!(scale), rotation, multiline);
        let angle = |s: &Session| match &s.doc().unwrap().model.iter().last().unwrap().kind {
            EntityKind::Insert(i) => i.attribs[0].multiline.as_ref().map(|m| m.mtext.rotation),
            _ => panic!("not a reference"),
        };
        let (h, turned) = (last(&s), angle(&s));
        assert_eq!(turned.is_some(), multiline);
        s.execute("properties.set", &json!({"handles": [h], "scale": 2})).unwrap();
        // A multiline attribute has the mean size, but keeps its angle.
        assert_eq!(angle(&s), turned);
        if !multiline {
            assert_like_a_new_reference(&s, &json!([2, 2]), rotation, &format!("scale {scale:?} at {rotation}"));
        }
    }
}

/// A negative scale turns the reference half way, and its attributes with it, as inserting at that
/// scale does.
#[test]
fn scale_in_properties_takes_a_negative_scale_like_a_new_reference() {
    for scale in [[-4, -1], [-1, -1], [-3, 1], [3, -1], [3, 1], [2, 2]] {
        for rotation in [0.0, 30.0] {
            for (to, multiline) in [(-2, false), (-2, true)] {
                let mut s = tagged_reference(&json!(scale), rotation, multiline);
                let h = last(&s);
                s.execute("properties.set", &json!({"handles": [h], "scale": to})).unwrap();
                let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
                assert_eq!(i.scale.xy(), Vec2::new(f64::from(to), f64::from(to)));
                let case = format!("scale {scale:?} at {rotation} to {to}");
                if multiline {
                    // Its text turns half way with the reference, as in a new one.
                    let text = |s: &Session| {
                        let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
                        i.attribs[0].multiline.as_ref().unwrap().mtext.clone()
                    };
                    let (got, want) = (text(&s), text(&tagged_reference(&json!(to), rotation, true)));
                    assert!(got.insert.xy().near(want.insert.xy(), 1e-7), "{case}");
                    assert_eq!(got.attach, want.attach, "{case}");
                    assert!(
                        Vec2::from_angle(got.rotation).near(Vec2::from_angle(want.rotation), 1e-7),
                        "{case}: {} is not {}",
                        got.rotation,
                        want.rotation
                    );
                } else {
                    assert_like_a_new_reference(&s, &json!(to), rotation, &case);
                }
            }
        }
    }
}

/// A reference has one angle, whether it was inserted at it or turned later, but the text of a
/// mirrored one is turned only by the second.
#[test]
fn scale_in_properties_fits_a_mirrored_reference_turned_after_insert() {
    for scale in [[1, -1], [3, -1]] {
        for inserted in [0.0, 30.0] {
            for how in ["rotate", "properties", "together"] {
                let mut s = tagged_reference(&json!(scale), inserted, false);
                let hs = [last(&s)];
                let turned = inserted + 90.0;
                match how {
                    "rotate" => drop(s.execute("rotate", &json!({"handles": hs, "base": [5, 5], "angle": 90})).unwrap()),
                    "properties" => drop(s.execute("properties.set", &json!({"handles": hs, "rotation": turned})).unwrap()),
                    _ => {}
                }
                let set = if how == "together" { json!({"handles": hs, "rotation": turned, "scale": 2}) } else { json!({"handles": hs, "scale": 2}) };
                s.execute("properties.set", &set).unwrap();
                assert_like_a_new_reference(&s, &json!([2, 2]), turned, &format!("scale {scale:?} at {inserted}, {how}"));
            }
        }
    }
}

/// MIRROR swaps left and right when it reverses the text. Scale must keep the resulting
/// justification and angle together, so the ink stays on the same side of the base point.
fn scale_reversed_attribute(x: i32, axes: &[[i32; 2]]) {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2, "justify": "ML"})).unwrap();
    let h = last(&s);
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [h], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [5, 5], "scale": [x, -1]})).unwrap();
    for end in axes {
        let h = last(&s);
        s.execute("mirror", &json!({"handles": [h], "p1": [5, 5], "p2": end, "erase": true})).unwrap();
    }
    let h = last(&s);
    let bounds = |s: &Session| cadcraft_geom::Bounds2::from_points(drawn(s));
    let EntityKind::Insert(i) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!("not a reference") };
    let positive_x = i.scale.x > 0.0;
    let before = bounds(&s);
    s.execute("properties.set", &json!({"handles": [h], "scale": 2})).unwrap();
    let after = bounds(&s);
    assert!((before.min.x > 5.0 && after.min.x > 5.0) || (before.max.x < 5.0 && after.max.x < 5.0), "{before:?} to {after:?}");
    if positive_x {
        assert!((after.width() - 2.0 * before.width()).abs() < 1e-6);
    }
}

#[test]
fn scale_after_a_vertical_mirror_keeps_the_reversed_attribute_on_its_side() {
    scale_reversed_attribute(-1, &[[5, 6]]);
}

#[test]
fn scale_after_two_mirrors_keeps_the_reversed_attribute_on_its_side() {
    scale_reversed_attribute(1, &[[5, 6], [6, 5]]);
}

/// MIRROR keeps centred text readable and moves its point across the line by the text height, with
/// its justification unchanged: the text is no longer where its reference places the definition, so
/// Scale must not take its angle from the definition.
#[test]
fn scale_after_two_mirrors_keeps_the_centred_attribute_where_it_is() {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2, "justify": "Center"})).unwrap();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [last(&s)], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [5, 5], "scale": [1, -1]})).unwrap();
    for end in [[5, 6], [6, 5]] {
        s.execute("mirror", &json!({"handles": [last(&s)], "p1": [5, 5], "p2": end, "erase": true})).unwrap();
    }
    let h = last(&s);
    let EntityKind::Insert(i) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!("not a reference") };
    let rotation = i.rotation.to_degrees();
    let before = cadcraft_geom::Bounds2::from_points(drawn(&s));
    s.execute("properties.set", &json!({"handles": [h], "scale": 2})).unwrap();
    let after = cadcraft_geom::Bounds2::from_points(drawn(&s));
    // The text keeps its side of the insertion point and doubles in size about it.
    let at = Vec2::new(5.0, 5.0);
    assert!(after.min.near(at + (before.min - at) * 2.0, 1e-6) && after.max.near(at + (before.max - at) * 2.0, 1e-6), "{before:?} to {after:?}");
    // And it lies across the same lines as a new reference at the new scale has its text (which
    // may face the other way, so its letters are not the same strokes).
    let mut fresh = Session::new();
    fresh.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2, "justify": "Center"})).unwrap();
    fresh.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [last(&fresh)], "keep": "delete"})).unwrap();
    fresh.execute("insert", &json!({"name": "B", "at": [5, 5], "scale": [2, 2], "rotation": rotation})).unwrap();
    let want = cadcraft_geom::Bounds2::from_points(drawn(&fresh));
    assert!((after.min.y - want.min.y).abs() < 1e-6 && (after.max.y - want.max.y).abs() < 1e-6, "{after:?} is not {want:?}");
    assert!((after.width() - want.width()).abs() < 1e-6, "{after:?} is not as wide as {want:?}");
}

#[test]
fn scale_after_a_mirror_with_negative_x_keeps_the_reversed_attribute_on_its_side() {
    scale_reversed_attribute(1, &[[5, 6]]);
}

#[test]
fn a_mirrored_multiline_attribute_and_its_grip_stay_together_without_a_definition() {
    let mut s = tagged_reference(&json!([1, -1]), 0.0, true);
    let h = last(&s);
    s.execute("battman", &json!({"name":"B","action":"remove","tag":"T","sync":false})).unwrap();
    s.execute("properties.set", &json!({"handles":[h],"scale":2})).unwrap();
    let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
    let a = &i.attribs[0];
    assert!(a.text.justify_point().near(a.multiline.as_ref().unwrap().mtext.insert.xy(), 1e-7));
}

#[test]
fn properties_keeps_a_missing_attribute_height_visible() {
    let mut s = tagged_reference(&json!([3, 1]), 0.0, false);
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!("insert") };
            i.attribs[0].text.height = 1e-9;
        })
        .unwrap();
    let before = size(&drawn(&s));
    s.execute("properties.set", &json!({"handles":[h.hex()],"scale":2})).unwrap();
    assert!(size(&drawn(&s)).y > before.y * 0.1);
}

#[test]
fn properties_scales_a_baseline_turned_over_by_mirror_about_its_grip() {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag":"T","default":"HELP","at":[0,0],"height":2})).unwrap();
    s.execute("block", &json!({"name":"B","base":[0,0],"handles":[last(&s)],"keep":"delete"})).unwrap();
    s.execute("insert", &json!({"name":"B","at":[5,5],"scale":[-1,-1]})).unwrap();
    s.execute("mirror", &json!({"handles":[last(&s)],"p1":[5,5],"p2":[6,5],"erase":true})).unwrap();
    let before = drawn(&s);
    s.execute("properties.set", &json!({"handles":[last(&s)],"scale":2})).unwrap();
    let after = drawn(&s);
    assert!(!before.is_empty() && before.len() == after.len());
    for (a, b) in before.into_iter().zip(after) {
        let at = Vec2::new(5.0, 5.0);
        assert!(b.near(at + (a - at) * 2.0, 1e-6));
    }
}

#[test]
fn scale_after_a_grip_move_removes_the_mirrored_references_stretch() {
    for scale in [[3, -1], [1, -3]] {
        let mut s = tagged_reference(&json!(scale), 0.0, false);
        let h = last(&s);
        let base = Vec2::new(5.0, 5.0);
        let moved = Vec2::new(8.0, 13.0);
        s.execute("grip.stretch", &json!({"handle":h, "index":1, "to":[moved.x,moved.y]})).unwrap();
        s.execute("properties.set", &json!({"handles":[h],"scale":2})).unwrap();
        let text = |s: &Session| {
            let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
            i.attribs[0].text.clone()
        };
        let got = text(&s);
        let fresh = text(&tagged_reference(&json!([2, 2]), 0.0, false));
        assert!((got.height - fresh.height).abs() < 1e-7 && (got.width_factor - fresh.width_factor).abs() < 1e-7);
        let local = moved - base;
        let expected = base + Vec2::new(local.x / f64::from(scale[0]), local.y / f64::from(scale[1])) * 2.0;
        assert!(got.justify_point().near(expected, 1e-7));
    }
}

#[test]
fn scale_from_a_negative_x_restores_the_multiline_direction_and_attachment() {
    for mirror in [false, true] {
        let scale = if mirror { [1, 1] } else { [-1, -1] };
        let mut s = tagged_reference(&json!(scale), 0.0, true);
        if mirror {
            s.execute("mirror", &json!({"handles":[last(&s)],"p1":[5,5],"p2":[6,5],"erase":true})).unwrap();
        }
        let multiline = |s: &Session| {
            let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
            i.attribs[0].multiline.as_ref().unwrap().mtext.clone()
        };
        s.execute("properties.set", &json!({"handles":[last(&s)],"scale":2})).unwrap();
        let fresh = tagged_reference(&json!([2, 2]), if mirror { 180.0 } else { 0.0 }, true);
        let (got, want) = (multiline(&s), multiline(&fresh));
        assert!(got.insert.xy().near(want.insert.xy(), 1e-7));
        assert_eq!(got.attach, want.attach);
        assert!(Vec2::from_angle(got.rotation).near(Vec2::from_angle(want.rotation), 1e-7));
    }
}

/// MIRROR can leave both scales positive on an uneven reference, with the attribute reversed: Scale
/// keeps it on its side at its width factor, and doesn't stretch it across the wrong axis.
#[test]
fn scale_after_a_mirror_leaves_both_scales_positive_keeps_the_reversed_attribute() {
    // Left text swaps to Right, which the justification tells. Centred and middle text are
    // reversed without a change of justification or of any point: only its angle tells.
    for justify in ["Left", "Center", "Middle"] {
        scale_after_a_mirror_leaves_both_scales_positive(justify);
    }
}

fn scale_after_a_mirror_leaves_both_scales_positive(justify: &str) {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2, "justify": justify})).unwrap();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [last(&s)], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [5, 5], "scale": [-3, 1], "rotation": 90})).unwrap();
    s.execute("mirror", &json!({"handles": [last(&s)], "p1": [5, 5], "p2": [5, 6], "erase": true})).unwrap();
    let attribute = |s: &Session| {
        let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
        i.attribs[0].text.clone()
    };
    let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
    assert!(i.scale.x > 0.0 && i.scale.y > 0.0 && i.scale.x != i.scale.y, "{:?}", i.scale);
    let (was, before) = (attribute(&s), cadcraft_geom::Bounds2::from_points(drawn(&s)));
    s.execute("properties.set", &json!({"handles": [last(&s)], "scale": 2})).unwrap();
    let (now, after) = (attribute(&s), cadcraft_geom::Bounds2::from_points(drawn(&s)));
    assert!(now.width_factor <= was.width_factor + 1e-9, "{} is wider than {}", now.width_factor, was.width_factor);
    // It takes the X ratio, 2 over 3, about the insertion point.
    let (at, ratio) = (Vec2::new(5.0, 5.0), 2.0 / 3.0);
    assert!(after.min.near(at + (before.min - at) * ratio, 1e-6) && after.max.near(at + (before.max - at) * ratio, 1e-6), "{before:?} to {after:?}");
}

/// A negative Scale on a reference that ends with two positive scales turns it half way, and the
/// attribute that keeps its place by the X ratio with it: it goes to the other side of the
/// insertion point with the rest of the block.
#[test]
fn a_negative_scale_turns_a_reversed_attribute_half_way_with_its_reference() {
    for justify in ["Left", "Center"] {
        let mut s = Session::new();
        s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2, "justify": justify})).unwrap();
        s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [last(&s)], "keep": "delete"})).unwrap();
        s.execute("insert", &json!({"name": "B", "at": [5, 5], "scale": [-3, 1], "rotation": 90})).unwrap();
        s.execute("mirror", &json!({"handles": [last(&s)], "p1": [5, 5], "p2": [5, 6], "erase": true})).unwrap();
        let before = drawn(&s);
        s.execute("properties.set", &json!({"handles": [last(&s)], "scale": -2})).unwrap();
        let after = drawn(&s);
        assert!(!before.is_empty() && before.len() == after.len());
        let at = Vec2::new(5.0, 5.0);
        for (a, b) in before.into_iter().zip(after) {
            assert!(b.near(at + (a - at) * (-2.0 / 3.0), 1e-6), "{justify}: {a:?} is not {b:?} turned");
        }
    }
}

/// A multiline attribute without a definition to say how it stands keeps its direction, and turns
/// half way with a reference that a negative Scale turns.
#[test]
fn a_negative_scale_turns_a_multiline_attribute_without_a_definition_half_way() {
    for scale in [[2, 2], [3, 1]] {
        let mut s = tagged_reference(&json!(scale), 30.0, true);
        let h = last(&s);
        s.execute("battman", &json!({"name": "B", "action": "remove", "tag": "T", "sync": false})).unwrap();
        let text = |s: &Session| {
            let EntityKind::Insert(i) = &s.doc().unwrap().model.last().unwrap().kind else { panic!("insert") };
            i.attribs[0].multiline.as_ref().unwrap().mtext.clone()
        };
        let was = text(&s);
        s.execute("properties.set", &json!({"handles": [h], "scale": -2})).unwrap();
        let now = text(&s);
        let turned = cadcraft_geom::norm_angle(was.rotation + std::f64::consts::PI);
        assert!(Vec2::from_angle(now.rotation).near(Vec2::from_angle(turned), 1e-7), "{scale:?}: {} is not {turned}", now.rotation);
    }
}

/// A uniformly mirrored array, its source opened and saved without an edit, keeps it as it was after
/// each save.
#[test]
fn saving_a_diagonally_mirrored_arrays_source_once_changes_nothing() {
    for angle in [45.0, 30.0] {
        let mut s = Session::new();
        tagged(&mut s);
        let array = json!({"handles": [last(&s)], "rows": 1, "cols": 2, "colSpacing": 30, "rowSpacing": 30, "base": [0, 0], "associative": true});
        s.execute("arrayrect", &array).unwrap();
        let (h, to) = (last(&s), Vec2::from_angle(f64::to_radians(angle)));
        s.execute("mirror", &json!({"handles": [h], "p1": [0, 0], "p2": [to.x, to.y], "erase": true})).unwrap();
        let h = last(&s);
        let before = drawn(&s);
        for save in 1..=2 {
            s.execute("arrayedit", &json!({"handle": h, "source": {}})).unwrap();
            s.execute("arrayclose", &json!({"save": true})).unwrap();
            let after = drawn(&s);
            assert_eq!(after.len(), before.len());
            for (a, b) in after.iter().zip(&before) {
                assert!(a.near(*b, 1e-6), "mirrored about {angle}, save {save}: {a:?} is not {b:?}");
            }
        }
    }
}
