//! `texts` (MCP `find_text`) filters block attributes by `tag` and `block`, and texts by `layout`.

use cadcraft_engine::Session;
use serde_json::{Value, json};

/// Blocks TB1 and TB2, each with attributes ITEM_NUMBER and PART_NUMBER; one reference of each
/// far apart, plus a free TEXT next to each; layouts A and B whose viewports show one tile each.
fn session() -> Session {
    let mut s = Session::new();
    for (name, item) in [("TB1", "I1"), ("TB2", "I2")] {
        s.execute("attdef", &json!({"tag": "ITEM_NUMBER", "default": item, "at": [0, 1], "height": 1.0})).unwrap();
        s.execute("attdef", &json!({"tag": "PART_NUMBER", "default": "P", "at": [0, 3], "height": 1.0})).unwrap();
        s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        s.execute("block", &json!({"name": name, "base": [0, 0], "keep": "delete", "handles": hs})).unwrap();
    }
    s.execute("insert", &json!({"name": "TB1", "at": [0, 0]})).unwrap();
    s.execute("insert", &json!({"name": "TB2", "at": [1000, 0]})).unwrap();
    s.execute("text", &json!({"at": [0, 20], "height": 1.0, "text": "note one"})).unwrap();
    s.execute("text", &json!({"at": [1000, 20], "height": 1.0, "text": "note two"})).unwrap();
    s.execute("layout.new", &json!({"name": "A", "window": [[-50, -50], [100, 50]]})).unwrap();
    s.execute("layout.new", &json!({"name": "B", "window": [[950, -50], [1100, 50]]})).unwrap();
    s
}

fn texts(s: &mut Session, p: Value) -> Vec<Value> {
    s.execute("texts", &p).unwrap()["texts"].as_array().unwrap().clone()
}

fn handles(rows: &[Value]) -> Vec<String> {
    rows.iter().map(|r| r["handle"].as_str().unwrap().to_string()).collect()
}

#[test]
fn tag_keeps_only_the_attributes_with_that_tag() {
    let mut s = session();
    let all = texts(&mut s, json!({}));
    let items = texts(&mut s, json!({"tag": "item*"}));
    assert!(!items.is_empty() && items.len() < all.len(), "{} of {}", items.len(), all.len());
    assert!(items.iter().all(|r| r["type"] == "Attribute" && r["tag"].as_str().unwrap().starts_with("ITEM")));
    let with_contains = texts(&mut s, json!({"tag": "ITEM_NUMBER", "contains": "i1"}));
    let by_contains = texts(&mut s, json!({"contains": "i1"}));
    assert!(!with_contains.is_empty() && with_contains.len() <= by_contains.len());
    assert!(handles(&with_contains).iter().all(|h| handles(&by_contains).contains(h)));
}

#[test]
fn block_keeps_only_the_attributes_of_that_blocks_references() {
    let mut s = session();
    let all = texts(&mut s, json!({}));
    let tb1 = texts(&mut s, json!({"block": "TB1"}));
    let tb2 = texts(&mut s, json!({"block": "tb2"}));
    assert!(!tb1.is_empty() && !tb2.is_empty() && tb1.len() < all.len());
    assert!(tb1.iter().all(|r| r["type"] == "Attribute" && r["at"][0].as_f64().unwrap() < 500.0));
    assert!(tb2.iter().all(|r| r["type"] == "Attribute" && r["at"][0].as_f64().unwrap() > 500.0));
    assert!(handles(&tb1).iter().all(|h| !handles(&tb2).contains(h)));
}

#[test]
fn layout_keeps_the_texts_its_viewports_show() {
    let mut s = session();
    let all = texts(&mut s, json!({}));
    let a = texts(&mut s, json!({"layout": "a"}));
    let b = texts(&mut s, json!({"layout": "B"}));
    assert!(!a.is_empty() && !b.is_empty());
    assert!(a.len() < all.len() && b.len() < all.len());
    assert!(handles(&a).iter().all(|h| !handles(&b).contains(h)), "tiles are apart");
    assert!(a.iter().all(|r| r["at"][0].as_f64().unwrap() < 500.0));
    assert!(b.iter().all(|r| r["at"][0].as_f64().unwrap() > 500.0));
}

#[test]
fn an_unknown_layout_is_an_error_not_every_text() {
    let mut s = session();
    assert!(s.execute("texts", &json!({"layout": "Nope"})).is_err());
}
