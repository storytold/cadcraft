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
