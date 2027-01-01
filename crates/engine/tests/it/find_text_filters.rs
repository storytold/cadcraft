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
fn block_keeps_a_dynamic_block_reference_whose_values_were_changed() {
    // Door has a visibility parameter and an attribute; changing the state of one of its two
    // references moves that one to an anonymous block.
    let mut s = super::dynamic_block_data::session_with(true);
    let changed = s.doc().unwrap().model.handles()[0].hex();
    s.execute("insert", &json!({"name": "Door", "at": [50, 0]})).unwrap();
    let before = handles(&texts(&mut s, json!({"block": "door"})));
    assert!(before.len() > 1 && before.contains(&changed));
    s.execute("blocks.reference.set", &json!({"handle": changed, "name": "Visibility1", "value": "Closed"})).unwrap();
    assert_eq!(handles(&texts(&mut s, json!({"block": "door"}))), before);
    assert!(texts(&mut s, json!({"block": "Window"})).is_empty());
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

#[test]
fn block_and_tag_take_comma_separated_lists() {
    let mut s = session();
    let one = texts(&mut s, json!({"block": "TB1"}));
    let both = texts(&mut s, json!({"block": "TB1,TB2"}));
    assert!(!one.is_empty() && both.len() > one.len());
    let item = texts(&mut s, json!({"tag": "item_number"}));
    let two_tags = texts(&mut s, json!({"tag": "ITEM_NUMBER, PART_NUMBER"}));
    assert!(!item.is_empty() && two_tags.len() > item.len());
}

#[test]
fn layer_combines_with_tag_block_and_layout_by_the_attributes_own_layer() {
    // Both references stay on layer 0; only their ITEM_NUMBER attributes are on layer ITEMS.
    let mut s = session();
    let d = s.doc_mut().unwrap();
    d.ensure_layer("ITEMS");
    for h in d.model.handles() {
        d.modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind {
                i.attribs.iter_mut().filter(|a| a.tag == "ITEM_NUMBER").for_each(|a| a.props.layer = Some("ITEMS".into()));
            }
        })
        .unwrap();
    }
    let on_layer = texts(&mut s, json!({"layer": "items"}));
    let all_filters = texts(&mut s, json!({"layer": "items", "tag": "ITEM*", "block": "TB1", "layout": "A"}));
    assert!(!all_filters.is_empty() && all_filters.len() < on_layer.len());
    assert!(all_filters.iter().all(|r| r["layer"] == "ITEMS" && r["text"] == "I1"));
    for p in [
        json!({"layer": "items", "tag": "PART_NUMBER"}),
        json!({"layer": "0", "tag": "ITEM_NUMBER"}),
        json!({"layer": "items", "block": "TB1", "layout": "B"}),
    ] {
        assert!(texts(&mut s, p.clone()).is_empty(), "{p}");
    }
}

#[test]
fn tag_and_block_match_as_given() {
    // Lower-cased whole, `ΟΣ` ends in a final sigma; lower-cased letter by letter, it does not.
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "ΟΣ", "default": "v", "at": [0, 1], "height": 1.0})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "ΟΣ", "base": [0, 0], "keep": "delete", "handles": hs})).unwrap();
    s.execute("insert", &json!({"name": "ΟΣ", "at": [0, 0]})).unwrap();
    assert!(!texts(&mut s, json!({})).is_empty());
    assert!(!texts(&mut s, json!({"tag": "ΟΣ"})).is_empty());
    assert!(!texts(&mut s, json!({"block": "ΟΣ"})).is_empty());
}

#[test]
fn contains_and_query_may_be_given_together_only_when_they_agree() {
    let mut s = session();
    assert!(s.execute("texts", &json!({"contains": "note one", "query": "note two"})).is_err());
    let agreed = texts(&mut s, json!({"contains": "NOTE ONE", "query": "note one"}));
    assert!(!agreed.is_empty());
}

#[test]
fn a_layout_is_found_by_its_name_as_given() {
    let mut s = session();
    s.execute("layout.new", &json!({"name": "Étage 1", "window": [[-50, -50], [100, 50]]})).unwrap();
    assert!(!texts(&mut s, json!({"layout": "Étage 1"})).is_empty());
}

/// Model texts at the given points on one layout "T" whose only viewport is 200 x 100 at scale 1
/// centred on the sheet point (500, 500), showing model (0, 0) there. Back in model space.
fn one_viewport(points: &[(&str, [f64; 2])], edit: impl FnOnce(&mut cadcraft_doc::Viewport)) -> Session {
    let mut s = Session::new();
    for (t, at) in points {
        s.execute("text", &json!({"at": at, "height": 1.0, "text": t})).unwrap();
    }
    s.execute("layout.new", &json!({"name": "T", "viewport": true, "window": [[-100, -50], [100, 50]]})).unwrap();
    let d = s.doc_mut().unwrap();
    let h = d.layout("T").unwrap().entities.iter().find(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Viewport(v) if v.id != 1)).unwrap().handle;
    d.modify_entity(h, |e| {
        if let cadcraft_doc::EntityKind::Viewport(v) = &mut e.kind {
            v.center = cadcraft_geom::Vec3::new(500.0, 500.0, 0.0);
            (v.width, v.height, v.view_height, v.view_center) = (200.0, 100.0, 100.0, cadcraft_geom::Vec2::ZERO);
            edit(v);
        }
    })
    .unwrap();
    s
}

fn shown(s: &mut Session) -> Vec<String> {
    texts(s, json!({"layout": "T"})).iter().map(|r| r["text"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_viewport_that_is_off_shows_no_texts() {
    let pts = [("inside", [10.0, 10.0])];
    let mut on = one_viewport(&pts, |_| {});
    assert_eq!(shown(&mut on), ["inside"]);
    let mut off = one_viewport(&pts, |v| v.on = false);
    assert!(shown(&mut off).is_empty());
}

#[test]
fn a_hidden_or_invisible_viewport_shows_no_texts() {
    let mut s = one_viewport(&[("inside", [10.0, 10.0])], |_| {});
    let h = {
        let d = s.doc().unwrap();
        d.layout("T").unwrap().entities.iter().find(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Viewport(v) if v.id != 1)).unwrap().handle
    };
    assert_eq!(shown(&mut s), ["inside"]);
    s.execute("layout.set", &json!({"name": "T"})).unwrap();
    s.execute("hideobjects", &json!({"handles": [h.hex()]})).unwrap();
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    let hidden = shown(&mut s);
    s.execute("unisolateobjects", &json!({})).unwrap();
    assert_eq!(shown(&mut s), ["inside"]);
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.visible = false).unwrap();
    let invisible = shown(&mut s);
    assert!(hidden.is_empty() && invisible.is_empty(), "hidden: {hidden:?}, invisible: {invisible:?}");
}

#[test]
fn a_twisted_viewport_shows_the_turned_area() {
    // Twisted 90 degrees, the sheet's 200 x 100 rectangle shows a model area 100 wide and 200 tall.
    let pts = [("tall", [0.0, 90.0]), ("wide", [90.0, 0.0])];
    let mut plain = one_viewport(&pts, |_| {});
    assert_eq!(shown(&mut plain), ["wide"]);
    let mut turned = one_viewport(&pts, |v| v.twist = std::f64::consts::FRAC_PI_2);
    assert_eq!(shown(&mut turned), ["tall"]);
}

#[test]
fn a_clipped_viewport_shows_only_what_is_inside_its_outline() {
    // Clipping a viewport shrinks its rectangle to the outline's bounding box, so a rectangular outline
    // cannot tell the outline from the rectangle. A triangle can: "cut" is inside the bounding box
    // but outside the outline (a plain rectangle test keeps it).
    let pts = [("kept", [-20.0, -20.0]), ("cut", [40.0, 40.0])];
    let mut s = one_viewport(&pts, |_| {});
    assert_eq!(shown(&mut s).len(), 2);
    let h = {
        let d = s.doc().unwrap();
        d.layout("T").unwrap().entities.iter().find(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Viewport(v) if v.id != 1)).unwrap().handle
    };
    s.execute("layout.set", &json!({"name": "T"})).unwrap();
    s.execute("vpclip", &json!({"handle": h.hex(), "points": [[450, 450], [550, 450], [450, 550]]})).unwrap();
    s.execute("layout.set", &json!({"name": "Model"})).unwrap();
    assert_eq!(shown(&mut s), ["kept"]);
}
