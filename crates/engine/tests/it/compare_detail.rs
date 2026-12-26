//! COMPARE says what changed inside a changed TEXT or block reference (#4582): the old and new
//! text, and the old and new value of each attribute. "old" is the other drawing, "new" this one.

use cadcraft_engine::Session;
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Attrib, Common, Drawing, EntityKind, Insert, Space, Text};
use serde_json::{Value, json};

fn handle_of(s: &Session, ty: &str) -> cadcraft_engine::doc::Handle {
    s.doc().unwrap().model.iter().find(|e| e.kind.type_name() == ty).unwrap().handle
}

/// "Drawing1" holds a text "Note" and a reference of PART with the attribute PART_NUMBER = "PN-100".
fn base() -> Session {
    let mut s = Session::new();
    s.execute("text", &json!({"at": [0, 10], "height": 1, "text": "Note"})).unwrap();
    let EntityKind::Text(t) = s.doc().unwrap().model.iter().find(|e| e.kind.type_name() == "Text").unwrap().kind.clone() else { unreachable!() };
    let attrib: Attrib =
        serde_json::from_value(json!({ "tag": "PART_NUMBER", "text": serde_json::to_value(Text { value: "PN-100".into(), ..t }).unwrap() })).unwrap();
    let insert = Insert {
        block: "PART".into(),
        insert: Vec3::new(5.0, 5.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![attrib],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
    s
}

/// Open a copy as "B", let `edit` change it, and compare it with "Drawing1".
fn compared(edit: impl FnOnce(&mut Session)) -> Value {
    let mut s = base();
    let d: Drawing = s.doc().unwrap().clone();
    s.open_drawing(d, "B", None);
    edit(&mut s);
    s.execute("compare", &json!({"document": "drawing1"})).unwrap()
}

fn entry<'a>(r: &'a Value, ty: &str) -> &'a Value {
    r["changed"].as_array().unwrap().iter().find(|c| c["type"] == ty).unwrap_or_else(|| panic!("no changed {ty} in {r}"))
}

#[test]
fn a_changed_text_reports_its_old_and_new_string() {
    let r = compared(|s| {
        let h = handle_of(s, "Text");
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Text(t) = &mut e.kind {
                    t.value = "Note 2".into()
                }
            })
            .unwrap();
    });
    let d = &entry(&r, "Text")["detail"]["text"];
    assert_eq!((d["old"].as_str(), d["new"].as_str()), (Some("Note"), Some("Note 2")), "{r}");
}

#[test]
fn a_changed_attribute_reports_its_tag_and_old_and_new_value() {
    let r = compared(|s| {
        let h = handle_of(s, "Block Reference");
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.attribs[0].text.value = "PN-200".into()
                }
            })
            .unwrap();
    });
    let d = &entry(&r, "Block Reference")["detail"];
    let a = &d["attribs"][0];
    assert_eq!((a["tag"].as_str(), a["old"].as_str(), a["new"].as_str()), (Some("PART_NUMBER"), Some("PN-100"), Some("PN-200")), "{r}");
    assert!(d.get("moved").is_none(), "{r}");
}

#[test]
fn moving_a_reference_is_not_reported_as_an_attribute_change() {
    let r = compared(|s| {
        let h = handle_of(s, "Block Reference");
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.insert.x += 3.0
                }
            })
            .unwrap();
    });
    let d = &entry(&r, "Block Reference")["detail"];
    assert_eq!(d["moved"], true, "{r}");
    assert!(d.get("attribs").is_none(), "{r}");
}

/// Give the reference of "B" (this drawing) the attribute values `here` and the one of "Drawing1"
/// (compared with) `there` (all of the tag PART_NUMBER), move the one in "B" by `dx`, and compare.
fn repeated(here: &[&str], there: &[&str], dx: f64) -> Value {
    let mut s = base();
    let h = handle_of(&s, "Block Reference");
    let set = |s: &mut Session, vals: &[&str], dx: f64| {
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    let first = i.attribs[0].clone();
                    i.attribs = vals.iter().map(|v| Attrib { text: Text { value: (*v).into(), ..first.text.clone() }, ..first.clone() }).collect();
                    i.insert.x += dx;
                }
            })
            .unwrap();
    };
    set(&mut s, there, 0.0);
    let d: Drawing = s.doc().unwrap().clone();
    s.open_drawing(d, "B", None);
    set(&mut s, here, dx);
    s.execute("compare", &json!({"document": "drawing1"})).unwrap()
}

/// The attribute changes as (tag, old, new): "old" and "new" must both be there, each a string or
/// null (`None`).
fn changes(r: &Value) -> Vec<(String, Option<String>, Option<String>)> {
    let list = entry(r, "Block Reference")["detail"]["attribs"].as_array().cloned().unwrap_or_default();
    let s = |a: &Value, k: &str| match a.get(k) {
        Some(Value::Null) => None,
        Some(Value::String(v)) => Some(v.clone()),
        v => panic!("attribute {k} must be a string or null, is {v:?} in {r}"),
    };
    list.iter().map(|a| (a["tag"].as_str().unwrap().to_owned(), s(a, "old"), s(a, "new"))).collect()
}

#[test]
fn moving_a_reference_with_a_repeated_tag_reports_no_attribute_change() {
    // "B" moved but its second PART_NUMBER is "B" in both drawings: not a change.
    let r = repeated(&["A", "B"], &["A", "B"], 3.0);
    assert!(changes(&r).is_empty(), "{r}");
    assert_eq!(entry(&r, "Block Reference")["detail"]["moved"], true, "{r}");
}

#[test]
fn a_change_of_the_second_of_a_repeated_tag_is_reported() {
    // This drawing has A, B; the other A, A: the second one changed from "A" to "B".
    let r = repeated(&["A", "B"], &["A", "A"], 0.0);
    assert_eq!(changes(&r), vec![("PART_NUMBER".into(), Some("A".into()), Some("B".into()))], "{r}");
    // The other way round, "B" to "A" is just as visible (it was hidden by matching the first).
    let r = repeated(&["A", "A"], &["A", "B"], 0.0);
    assert_eq!(changes(&r), vec![("PART_NUMBER".into(), Some("B".into()), Some("A".into()))], "{r}");
}

#[test]
fn an_attribute_added_or_removed_is_reported_with_null() {
    let r = repeated(&["A", "B"], &["A"], 0.0);
    assert_eq!(changes(&r), vec![("PART_NUMBER".into(), None, Some("B".into()))], "{r}");
    let r = repeated(&["A"], &["A", "B"], 0.0);
    assert_eq!(changes(&r), vec![("PART_NUMBER".into(), Some("B".into()), None)], "{r}");
}

#[test]
fn a_text_that_moved_says_so() {
    let r = compared(|s| {
        let h = handle_of(s, "Text");
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Text(t) = &mut e.kind {
                    t.insert.x += 3.0
                }
            })
            .unwrap();
    });
    assert_eq!(entry(&r, "Text")["detail"]["moved"], true, "{r}");
}

#[test]
fn a_new_value_of_justified_text_that_stays_in_place_is_not_a_move() {
    // A value edit of justified text moves the stored insertion point to the alignment point (the
    // writer then recomputes the baseline); the text is still placed by the same point.
    let mut s = Session::new();
    s.execute("text", &json!({"at": [0, 10], "height": 1, "text": "Note", "justify": "MC"})).unwrap();
    let h = handle_of(&s, "Text");
    // As read from a file: the insertion point is the computed start of the baseline.
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.insert = Vec3::new(-2.0, 9.5, 0.0)
            }
        })
        .unwrap();
    let d: Drawing = s.doc().unwrap().clone();
    s.open_drawing(d, "B", None);
    s.execute("properties.set", &json!({"handles": [h.hex()], "text": "A longer note"})).unwrap();
    let r = s.execute("compare", &json!({"document": "drawing1"})).unwrap();
    let d = &entry(&r, "Text")["detail"];
    assert_eq!(d["text"]["new"], "A longer note", "{r}");
    assert!(d.get("moved").is_none(), "{r}");
}

#[test]
fn an_ltscale_difference_below_the_matcher_precision_is_no_change() {
    let r = compared(|s| {
        let h = handle_of(s, "Text");
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.ltscale += 4e-7).unwrap();
    });
    assert!(r["changed"].as_array().unwrap().is_empty(), "{r}");
}

#[test]
fn a_block_name_that_differs_only_in_case_is_reported_as_a_block_change() {
    let r = compared(|s| {
        let h = handle_of(s, "Block Reference");
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.block = "part".into()
                }
            })
            .unwrap();
    });
    assert!(!entry(&r, "Block Reference")["detail"]["block"].is_null(), "{r}");
}

/// `base` with a second attribute, BATCH, and a copy opened as "B".
fn two_attributes() -> Session {
    let mut s = base();
    let h = handle_of(&s, "Block Reference");
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                let mut a = i.attribs[0].clone();
                a.tag = "BATCH".into();
                a.text.insert.y += 2.0;
                i.attribs.push(a);
            }
        })
        .unwrap();
    let d: Drawing = s.doc().unwrap().clone();
    s.open_drawing(d, "B", None);
    s
}

#[test]
fn an_attribute_moved_by_its_grip_is_reported_as_moved() {
    let mut s = two_attributes();
    let h = handle_of(&s, "Block Reference");
    // Grip 0 is the insertion point, grip 1 the first attribute.
    s.execute("grip.stretch", &json!({ "handle": h.hex(), "index": 1, "to": [8, 13] })).unwrap();
    let r = s.execute("compare", &json!({"document": "drawing1"})).unwrap();
    let d = &entry(&r, "Block Reference")["detail"];
    assert_eq!(d["attribs"], json!([{ "tag": "PART_NUMBER", "moved": true }]), "{r}");
    assert!(d.get("moved").is_none(), "{r}");
}

#[test]
fn attributes_that_follow_a_rotated_and_scaled_reference_are_not_moved() {
    let mut s = two_attributes();
    let h = handle_of(&s, "Block Reference");
    s.execute("properties.set", &json!({"handles": [h.hex()], "rotation": 30})).unwrap();
    s.execute("properties.set", &json!({"handles": [h.hex()], "scale": 2})).unwrap();
    let r = s.execute("compare", &json!({"document": "drawing1"})).unwrap();
    let d = &entry(&r, "Block Reference")["detail"];
    assert_eq!((d["rotated"].as_bool(), d["scaled"].as_bool()), (Some(true), Some(true)), "{r}");
    assert!(d.get("attribs").is_none(), "{r}");
}
