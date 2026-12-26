//! MIRROR keeps a block reference's attributes reading forward, as it keeps TEXT and ATTDEF: an
//! attribute keeps its angle and its justification, and its placement point lands at the mirror
//! image of where it was. Before, the attribute took the mirror's turn and read upside down about
//! a vertical mirror line.

use cadcraft_doc::{EntityKind, HAlign, Handle, Insert, MText, MultilineAttrib, VAlign};
use cadcraft_engine::Session;
use cadcraft_geom::{Mat3, Vec2, Vec3};
use serde_json::{Value, json};

fn handle(r: &Value) -> Handle {
    r["handle"].as_str().or_else(|| r["handles"][0].as_str()).and_then(Handle::parse_hex).unwrap()
}

/// Block A (a circle and attribute TAG at (0, 2), with the given extra ATTDEF options) referenced
/// at (10, 0) with TAG "hello" and the given extra INSERT options.
fn block_ref_with_attr(attdef: Value, insert: Value) -> (Session, Handle) {
    let mut s = Session::new();
    let mut p = json!({"tag": "TAG", "default": "a", "at": [0, 2], "height": 1.0});
    p.as_object_mut().unwrap().extend(attdef.as_object().unwrap().clone());
    s.execute("attdef", &p).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "A", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    let mut p = json!({"name": "A", "at": [10, 0], "attribs": {"TAG": "hello"}});
    p.as_object_mut().unwrap().extend(insert.as_object().unwrap().clone());
    let r = s.execute("insert", &p).unwrap();
    (s, handle(&r))
}

fn insert(s: &Session, h: Handle) -> Insert {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Insert(i) => i.clone(),
        k => panic!("not a block reference: {k:?}"),
    }
}

fn mirror(s: &mut Session, hs: &[Handle], p1: [f64; 2], p2: [f64; 2]) {
    let hs: Vec<String> = hs.iter().map(|h| h.hex()).collect();
    s.execute("mirror", &json!({"handles": hs, "p1": p1, "p2": p2, "erase": true})).unwrap();
}

/// The angle between two directions, in degrees, from 0 to 180.
fn apart(a: f64, b: f64) -> f64 {
    (a - b).sin().atan2((a - b).cos()).abs().to_degrees()
}

/// The issue's case: with MIRRTEXT 0 a reference mirrored about a vertical line keeps its
/// attribute's text pointing right instead of turning it 180 degrees.
#[test]
fn mirrored_block_reference_keeps_its_attributes_readable() {
    let (mut s, h) = block_ref_with_attr(json!({}), json!({}));
    assert_eq!(s.doc().unwrap().header.i64("MIRRTEXT", 0), 0);
    mirror(&mut s, &[h], [0.0, 0.0], [0.0, 10.0]);
    let rot = insert(&s, h).attribs[0].text.rotation;
    assert!(rot.cos() > 0.0, "the mirrored attribute reads upside down: rotation {} degrees", rot.to_degrees());
}

/// About vertical and slanted mirror lines, with MIRRTEXT 0 and 1, an attribute ends at the same
/// angle as a TEXT at the same angle mirrored with it.
#[test]
fn a_mirrored_attribute_turns_as_a_text_does() {
    for mirrtext in [0, 1] {
        for (p1, p2) in [([0.0, 0.0], [0.0, 10.0]), ([0.0, 0.0], [10.0, 10.0]), ([3.0, -2.0], [13.0, 3.0])] {
            let (mut s, h) = block_ref_with_attr(json!({}), json!({"rotation": 20}));
            s.execute("setvar", &json!({"name": "MIRRTEXT", "value": mirrtext})).unwrap();
            let t = handle(&s.execute("text", &json!({"at": [30, 30], "text": "T", "height": 1, "rotation": 20})).unwrap());
            mirror(&mut s, &[h, t], p1, p2);
            let EntityKind::Text(text) = &s.doc().unwrap().entity(t).unwrap().kind.clone() else { panic!("not a text") };
            let attr = insert(&s, h).attribs[0].text.rotation;
            assert!(
                apart(attr, text.rotation) < 1e-6,
                "MIRRTEXT {mirrtext}, line {p1:?}-{p2:?}: attribute at {}, text at {} degrees",
                attr.to_degrees(),
                text.rotation.to_degrees()
            );
        }
    }
}

/// An attribute with its own angle and justification keeps both, and the point it is placed by
/// lands at the mirror image of where it was, so it stays beside the mirrored block.
#[test]
fn a_mirrored_attribute_keeps_its_justification_at_the_mirrored_point() {
    let (p1, p2) = ([0.0, 0.0], [10.0, 4.0]);
    let (mut s, h) = block_ref_with_attr(json!({"justify": "MR", "rotation": 15}), json!({"rotation": 30}));
    let before = insert(&s, h).attribs[0].text.clone();
    mirror(&mut s, &[h], p1, p2);
    let after = insert(&s, h).attribs[0].text.clone();
    let m = Mat3::mirror(Vec2::new(p1[0], p1[1]), Vec2::new(p2[0], p2[1]));
    let want = m.apply(before.justify_point());
    assert!(after.justify_point().near(want, 1e-9), "placed at {:?}, its mirror image is {want:?}", after.justify_point());
    assert!(apart(after.rotation, before.rotation) < 1e-6, "turned from {} to {} degrees", before.rotation.to_degrees(), after.rotation.to_degrees());
    assert_eq!((after.halign, after.valign), (HAlign::Right, VAlign::Middle));
}

/// A multiline attribute's text is mirrored as it was before (the fix is about the single-line text).
#[test]
fn a_mirrored_multiline_attribute_moves_as_before() {
    let (mut s, h) = block_ref_with_attr(json!({}), json!({}));
    let mtext = MText {
        insert: Vec3::new(10.0, 2.0, 0.0),
        height: 1.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "hello".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let ml = MultilineAttrib { mtext, read_as: "hello".into() };
    let set = ml.clone();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].multiline = Some(set.clone());
            }
        })
        .unwrap();
    let (p1, p2) = ([0.0, 0.0], [0.0, 10.0]);
    mirror(&mut s, &[h], p1, p2);
    let want = ml.transformed(&Mat3::mirror(Vec2::new(p1[0], p1[1]), Vec2::new(p2[0], p2[1]))).mtext;
    let got = insert(&s, h).attribs[0].multiline.clone().unwrap().mtext;
    assert!(got.insert.xy().near(want.insert.xy(), 1e-9) && apart(got.rotation, want.rotation) < 1e-6, "{got:?} vs {want:?}");
}

/// EXPLODE after MIRROR gives attribute definitions that read forward like the attribute did.
#[test]
fn exploding_a_mirrored_reference_keeps_its_attribute_readable() {
    let (mut s, h) = block_ref_with_attr(json!({}), json!({}));
    mirror(&mut s, &[h], [0.0, 0.0], [0.0, 10.0]);
    let attr = insert(&s, h).attribs[0].text.rotation;
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    let d = s.doc().unwrap();
    let defs: Vec<f64> = d.model.iter().filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.rotation) } else { None }).collect();
    assert!(!defs.is_empty(), "EXPLODE left no attribute definition");
    for r in defs {
        assert!(r.cos() > 0.0 && apart(r, attr) < 1e-6, "exploded at {} degrees, the attribute was at {}", r.to_degrees(), attr.to_degrees());
    }
}

/// UNDO puts a mirrored reference's attribute back where and as it was.
#[test]
fn undoing_a_mirror_restores_the_attribute() {
    let (mut s, h) = block_ref_with_attr(json!({"justify": "MR"}), json!({"rotation": 30}));
    let before = insert(&s, h).attribs[0].text.clone();
    mirror(&mut s, &[h], [0.0, 0.0], [0.0, 10.0]);
    assert!(!insert(&s, h).attribs[0].text.justify_point().near(before.justify_point(), 1e-6));
    s.execute("undo", &json!({})).unwrap();
    let after = insert(&s, h).attribs[0].text.clone();
    assert!(after.justify_point().near(before.justify_point(), 1e-9) && apart(after.rotation, before.rotation) < 1e-9, "{after:?} vs {before:?}");
}
