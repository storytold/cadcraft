//! -ATTEDIT's block name specification reaches a dynamic block reference whose values were changed,
//! which shows an anonymous copy (`*U…`) of its block.

use cadcraft_doc::EntityKind;
use cadcraft_engine::Session;
use serde_json::{Value, json};

/// Two references of the dynamic block Door with attribute NO "1", the first with its visibility
/// state changed, so it points at an anonymous block.
struct Doors {
    s: Session,
    changed: String,
    plain: String,
}

fn doors() -> Doors {
    let mut s = super::dynamic_block_data::session_with(true);
    let changed = s.doc().unwrap().model.handles()[0].hex();
    let plain = s.execute("insert", &json!({"name": "Door", "at": [50, 0]})).unwrap()["handle"].as_str().unwrap().to_string();
    s.execute("blocks.reference.set", &json!({"handle": changed, "name": "Visibility1", "value": "Closed"})).unwrap();
    Doors { s, changed, plain }
}

/// The block reference `handle` points at, and its NO value.
fn reference(s: &Session, handle: &str) -> (String, String) {
    let h = cadcraft_doc::Handle::parse_hex(handle).unwrap();
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a block reference") };
    (i.block.clone(), i.attribs.iter().find(|a| a.tag == "NO").unwrap().text.value.clone())
}

fn matches(s: &mut Session, block: &str) -> Vec<Value> {
    s.execute("-attedit", &json!({"block": block, "find": "1"})).unwrap()["matches"].as_array().unwrap().clone()
}

#[test]
fn a_block_specification_edits_a_dynamic_block_reference_whose_values_were_changed() {
    let Doors { mut s, changed, plain } = doors();
    assert!(reference(&s, &changed).0.starts_with('*'));
    s.execute("-attedit", &json!({"block": "Window", "find": "1", "replace": "7"})).unwrap();
    assert_eq!((reference(&s, &changed).1, reference(&s, &plain).1), ("1".into(), "1".into()));
    s.execute("-attedit", &json!({"block": "do*", "find": "1", "replace": "7"})).unwrap();
    assert_eq!((reference(&s, &changed).1, reference(&s, &plain).1), ("7".into(), "7".into()));
}

#[test]
fn the_match_list_names_the_dynamic_block_and_the_anonymous_name_still_matches() {
    let Doors { mut s, changed, .. } = doors();
    let anonymous = reference(&s, &changed).0;
    let by_anonymous = matches(&mut s, &anonymous);
    assert_eq!(by_anonymous.len(), 1, "{by_anonymous:?}");
    assert_eq!(by_anonymous[0]["handle"], changed.as_str());
    assert_eq!(by_anonymous[0]["block"], "Door");
    assert!(matches(&mut s, "door").iter().any(|m| m["handle"] == changed.as_str() && m["block"] == "Door"));
}
