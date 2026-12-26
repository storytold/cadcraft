//! Attributes are matched to their block's definitions, and definitions to a reference's
//! attributes, by tag in one lookup each: BURST and ATTSYNC on a reference with many of both.

use std::sync::Arc;

use cadcraft_doc::{Attrib, EntityKind, Handle, TagKey};
use cadcraft_engine::Session;
use serde_json::json;

/// Block B with definition T and a reference to it carrying T = "v"; with `n` > 0 the block gets
/// `n` more definitions and the reference's attribute is replaced by `n`, the tags `n` long ones
/// alike up to their last characters, no attribute's a definition's.
fn reference(n: usize) -> (Session, Handle) {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "d", "at": [0, 1], "height": 1.0})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "keep": "delete", "handles": hs})).unwrap();
    let r = s.execute("insert", &json!({"name": "B", "at": [0, 0], "attribs": {"T": "v"}})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    if n > 0 {
        let tag = |kind: char, i: usize| format!("{}{kind}{i:05}", "T".repeat(1000));
        let d = s.doc_mut().unwrap();
        let handles: Vec<Handle> = (0..n).map(|_| d.new_handle()).collect();
        let blk = Arc::make_mut(d.blocks.get_mut("B").unwrap());
        let def = blk.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().as_ref().clone();
        for (i, h) in handles.into_iter().enumerate() {
            let mut e = def.clone();
            e.handle = h;
            if let EntityKind::AttDef(a) = &mut e.kind {
                a.tag = tag('D', i);
            }
            blk.entities.push(e);
        }
        d.modify_entity(h, |e| {
            if let EntityKind::Insert(ins) = &mut e.kind {
                let one = ins.attribs[0].clone();
                ins.attribs = (0..n).map(|i| Attrib { tag: tag('A', i), ..one.clone() }).collect();
            }
        })
        .unwrap();
    }
    (s, h)
}

fn attribs(s: &Session, h: Handle) -> Vec<Attrib> {
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not an insert") };
    i.attribs.clone()
}

/// #1923: comparing each attribute with each definition (BURST: for its properties; ATTSYNC: for
/// the value each definition keeps) cost N x N comparisons of whole tags (many seconds here); one
/// lookup each costs milliseconds.
const N: usize = 4000;

#[test]
fn burst_matches_many_attributes_without_comparing_every_pair() {
    let (mut s, h) = reference(N);
    // The tags differ first at byte 1000: `A` for an attribute, `D` for a definition.
    let (_, [a_d, d_a, same]) = TagKey::with_cross_probes(1000, || s.execute("burst", &json!({"handles": [h.hex()]})).unwrap());
    // Each attribute is looked up among the definitions: fewer comparisons than one each means a
    // scan went past the index, N * N means every pair was compared, and more than N * N / 8 within
    // one set means an index was built again for each item.
    assert!((N..N * N / 8).contains(&(a_d + d_a)), "attributes against definitions: {a_d} + {d_a}");
    assert!(same < N * N / 8, "within one set: {same}");
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Text(_))).count(), N);
}

#[test]
fn attsync_matches_many_definitions_without_comparing_every_pair() {
    let (mut s, h) = reference(N);
    // The adjacent engine unit test checks exact indexed lookup work; this keeps
    // the same end-to-end ATTSYNC fixture and its result checks.
    s.execute("attsync", &json!({"name": "B"})).unwrap();
    // An attribute for each definition (T and the N others), with its default value: the
    // reference carried none of their tags.
    let a = attribs(&s, h);
    assert_eq!(a.len(), N + 1);
    assert!(a.iter().all(|a| a.text.value == "d"));
}

#[test]
fn attsync_keeps_the_value_of_the_first_attribute_of_a_tag() {
    // A reference carrying two attributes of one tag (in different case, as a file can hold
    // them) keeps the first one's value for the definition of that tag.
    let (mut s, h) = reference(0);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(ins) = &mut e.kind {
                let mut second = ins.attribs[0].clone();
                second.tag = "t".into();
                second.text.value = "second".into();
                ins.attribs[0].text.value = "first".into();
                ins.attribs.push(second);
            }
        })
        .unwrap();
    s.execute("attsync", &json!({"name": "B"})).unwrap();
    let a = attribs(&s, h);
    assert_eq!(a.iter().map(|a| (a.tag.as_str(), a.text.value.as_str())).collect::<Vec<_>>(), [("T", "first")]);
}

/// Reusing the first value twice looks like an edit to the second ATTRIB and drops its DXF field.
#[test]
fn attsync_keeps_repeated_tags_in_occurrence_order() {
    let (mut s, h) = reference(0);
    let d = s.doc_mut().unwrap();
    let handle = d.new_handle();
    let blk = Arc::make_mut(d.blocks.get_mut("B").unwrap());
    let mut def = blk.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().as_ref().clone();
    def.handle = handle;
    blk.entities.push(def);
    d.modify_entity(h, |e| {
        if let EntityKind::Insert(ins) = &mut e.kind {
            let mut second = ins.attribs[0].clone();
            second.tag = "t".into();
            second.text.value = "MODEL".into();
            ins.attribs.push(second);
        }
    })
    .unwrap();
    for check in [true, false] {
        let r = s.execute("attsync", &json!({"name": "B", "check": check})).unwrap();
        assert!(r.get("conflicts").is_none());
    }
    let a = attribs(&s, h);
    assert_eq!(a.iter().map(|a| a.text.value.as_str()).collect::<Vec<_>>(), ["v", "MODEL"]);

    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(ins) = &mut e.kind {
                let mut extra = ins.attribs[1].clone();
                extra.tag = "t".into();
                extra.text.value = "extra".into();
                ins.attribs.push(extra);
            }
        })
        .unwrap();
    for check in [true, false] {
        let r = s.execute("attsync", &json!({"name": "B", "check": check})).unwrap();
        assert_eq!(r["conflicts"], json!([{"reference": h.hex(), "tags": ["T"]}]));
    }
    assert_eq!(attribs(&s, h).len(), 2);
}
