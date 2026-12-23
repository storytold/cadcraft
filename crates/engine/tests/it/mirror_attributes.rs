//! MIRROR keeps a block reference's attributes readable, over the place their mirror image takes
//! (#4395), instead of turning them upside down.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Insert, MText, MultilineAttrib, ViewportBounds};
use cadcraft_engine::geom::Bounds2;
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

/// Where the reference's attribute is drawn (its block holds nothing else).
fn drawn(s: &Session, h: Handle) -> Bounds2 {
    let d = s.doc().unwrap();
    ViewportBounds::new(&[]).entity_bounds(d, d.entity(h).unwrap())
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn a_mirrored_attribute_reads_forward_over_its_mirror_image() {
    for justify in ["L", "C", "R", "M", "TL", "BR"] {
        let (mut s, h) = reference(json!({ "justify": justify }));
        let from = drawn(&s, h);
        let copy = mirrored(&mut s, h, [100.0, 200.0]);
        let (a, to) = (insert(&s, copy).attribs.remove(0), drawn(&s, copy));
        assert!(near(a.text.rotation, 0.0, 1e-9), "{justify}: turned to {}", a.text.rotation);
        assert!(near(to.min.x, 200.0 - from.max.x, 1e-6) && near(to.max.x, 200.0 - from.min.x, 1e-6), "{justify}: {from:?} to {to:?}");
        assert!(near(to.min.y, from.min.y, 1e-6) && near(to.max.y, from.max.y, 1e-6), "{justify}: {from:?} to {to:?}");
    }
}

#[test]
fn mirroring_twice_gives_the_attribute_back() {
    // Across the text, along it, and at an angle.
    for p2 in [[100.0, 200.0], [300.0, 0.0], [200.0, 100.0]] {
        let (mut s, h) = reference(json!({}));
        let once = mirrored(&mut s, h, p2);
        let r = insert(&s, once).attribs[0].text.rotation.to_degrees();
        assert!(!(91.0..=269.0).contains(&r), "{p2:?}: reads upside down at {r}");
        let twice = mirrored(&mut s, once, p2);
        let (a, b) = (&insert(&s, h).attribs[0].text, &insert(&s, twice).attribs[0].text);
        assert_eq!((a.halign, a.valign), (b.halign, b.valign), "{p2:?}");
        assert!(a.justify_point().dist(b.justify_point()) < 1e-6, "{p2:?}: {a:?} came back as {b:?}");
        assert!(near(a.rotation.sin(), b.rotation.sin(), 1e-9) && near(a.rotation.cos(), b.rotation.cos(), 1e-9), "{p2:?}");
    }
}

/// Gives the reference's attribute a multiline text.
fn make_multiline(s: &mut Session, h: Handle) {
    let at = insert(s, h).attribs[0].text.insert;
    let mtext = json!({ "insert": at, "height": 4, "width": 0, "attach": 1, "rotation": 0, "style": "Standard", "contents": "one\\Pthree" });
    let multiline = MultilineAttrib { mtext: serde_json::from_value::<MText>(mtext).unwrap(), read_as: "F2".into() };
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
    let (mut s, h) = reference(json!({}));
    make_multiline(&mut s, h);
    let from = drawn(&s, h);
    let copy = mirrored(&mut s, h, [100.0, 200.0]);
    let t = insert(&s, copy).attribs[0].multiline_text().unwrap();
    assert!(near(t.rotation, 0.0, 1e-9), "turned to {}", t.rotation);
    let to = drawn(&s, copy);
    assert!(near(to.min.x, 200.0 - from.max.x, 1e-6) && near(to.min.y, from.min.y, 1e-6), "{from:?} to {to:?}");
}

#[test]
fn turning_the_reference_still_turns_its_attribute() {
    let (mut s, h) = reference(json!({}));
    s.execute("rotate", &json!({ "handles": [h.hex()], "base": [60, 70], "angle": 180 })).unwrap();
    assert!(near(insert(&s, h).attribs[0].text.rotation.to_degrees(), 180.0, 1e-6));
}
