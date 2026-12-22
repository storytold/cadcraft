use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, EntityKind, ReplacedItem};
use serde_json::json;

fn siblings() -> Session {
    let mut s = Session::new();
    for name in ["TAG", "tag"] {
        s.doc_mut().unwrap().blocks.insert(name.into(), Arc::new(Block::new(name)));
    }
    s
}

#[test]
fn redefining_a_block_keeps_the_other_spelling_and_its_geometry() {
    let mut s = siblings();
    let other = s.doc().unwrap().blocks["TAG"].clone();
    s.execute("circle", &json!({"center":[0,0],"radius":2})).unwrap();
    let circle = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("block", &json!({"name":"tag","handles":[circle.hex()],"keep":"retain","annotative":true})).unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert!(Arc::ptr_eq(&blocks["TAG"], &other));
    assert!(blocks["tag"].annotative);
    assert_eq!(blocks["tag"].entities.len(), 1);
}

#[test]
fn rename_only_repoints_references_to_the_selected_definition() {
    let mut s = siblings();
    for name in ["TAG", "tag"] {
        s.execute("insert", &json!({"name":name, "at":[0,0]})).unwrap();
    }
    s.execute("rename", &json!({"table":"block","from":"tag","to":"Suite"})).unwrap();
    let d = s.doc().unwrap();
    let names: Vec<_> = d
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i.block.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["TAG", "Suite"]);
    assert!(d.blocks.contains_key("TAG"));
    assert!(!d.blocks.contains_key("tag"));
}

#[test]
fn rename_at_the_prompts_refuses_the_other_spelling() {
    let mut s = siblings();
    let before = s.doc().unwrap().blocks.clone();
    for answer in ["-rename", "block", "tag", "TAG"] {
        s.cmdline(answer).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.log.iter().any(|m| m.contains("already exists")), "{:?}", s.log);
    assert!(["TAG", "tag"].iter().all(|n| Arc::ptr_eq(&s.doc().unwrap().blocks[*n], &before[*n])));
}

#[test]
fn replacing_one_spelling_does_not_change_the_other_insert() {
    let mut s = siblings();
    s.doc_mut().unwrap().blocks.insert("Suite".into(), Arc::new(Block::new("Suite")));
    for name in ["TAG", "tag"] {
        s.execute("insert", &json!({"name":name, "at":[0,0]})).unwrap();
    }
    let result = s.execute("blockreplace", &json!({"block":"tag","with":"Suite","purge":false})).unwrap();
    assert_eq!(result["replaced"], 1);
    let d = s.doc().unwrap();
    assert!(matches!(&d.model.iter().next().unwrap().kind, EntityKind::Insert(i) if i.block == "TAG"));
}

#[test]
fn entmake_keeps_the_other_definition() {
    use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};

    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = siblings();
    let other = s.doc().unwrap().blocks["TAG"].clone();
    s.cmdline(
        r#"(progn (entmake '((0 . "BLOCK") (2 . "tag") (70 . 0) (10 0.0 0.0 0.0)))
                  (entmake '((0 . "LINE") (10 0.0 0.0 0.0) (11 2.0 0.0 0.0)))
                  (entmake '((0 . "ENDBLK"))))"#,
    )
    .unwrap();
    let d = s.doc().unwrap();
    assert!(Arc::ptr_eq(&d.blocks["TAG"], &other));
    assert_eq!(d.blocks["tag"].entities.len(), 1);
}

#[test]
fn dimension_geometry_follows_only_the_named_definition() {
    let mut s = siblings();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[10,0],"at":[5,3]})).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = Some("tag".into());
            }
        })
        .unwrap();
    s.execute("rename", &json!({"table":"block","from":"tag","to":"Suite"})).unwrap();
    assert!(matches!(&s.doc().unwrap().entity(h).unwrap().kind, EntityKind::Dimension(dm) if dm.block.as_deref() == Some("Suite")));
}

fn attdef(s: &mut Session, block: &str) {
    s.execute("attdef", &json!({"tag":"A","prompt":"A?","default":"a","at":[0,0],"height":1.0})).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("block", &json!({"name":block,"handles":[h.hex()],"keep":"delete"})).unwrap();
}

/// `TAG` and `tag`, where the `TAG` entry holds a definition whose own name reads `tag`.
fn mismatched() -> Session {
    let mut s = siblings();
    attdef(&mut s, "TAG");
    let mut b = (*s.doc().unwrap().blocks["TAG"]).clone();
    b.name = "tag".into();
    s.doc_mut().unwrap().blocks.insert("TAG".into(), Arc::new(b));
    s
}

fn insert(s: &mut Session, name: &str) -> cadcraft_engine::doc::Handle {
    let r = s.execute("insert", &json!({"name":name,"at":[0,0]})).unwrap();
    cadcraft_engine::doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
}

#[test]
fn a_block_can_contain_the_other_spelling_but_not_itself() {
    let mut s = siblings();
    let other = insert(&mut s, "TAG");
    let own = insert(&mut s, "tag");
    s.execute("block", &json!({"name":"tag","handles":[other.hex()],"keep":"retain"})).unwrap();
    assert!(s.execute("block", &json!({"name":"tag","handles":[own.hex()],"keep":"retain"})).is_err());
}

#[test]
fn a_self_reference_is_found_through_either_spelling() {
    for order in [["TAG", "tag"], ["tag", "TAG"]] {
        let mut s = siblings();
        s.doc_mut().unwrap().blocks.insert("Suite".into(), Arc::new(Block::new("Suite")));
        let suite = insert(&mut s, "Suite");
        s.execute("block", &json!({"name":"tag","handles":[suite.hex()],"keep":"delete"})).unwrap();
        let handles: Vec<_> = order.iter().map(|name| insert(&mut s, name).hex()).collect();
        assert!(s.execute("block", &json!({"name":"Suite","handles":handles,"keep":"retain"})).is_err());
    }
}

#[test]
fn battman_edits_the_picked_references_definition() {
    let mut s = mismatched();
    let other = s.doc().unwrap().blocks["tag"].clone();
    let h = insert(&mut s, "TAG");
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.block = "TAG".into();
                i.attribs[0].text.value = "entered".into();
            }
        })
        .unwrap();
    s.set_selection(vec![h]);
    for answer in ["battman", "e", "a", "t", "ITEM", "x"] {
        s.cmdline(answer).unwrap();
    }
    let d = s.doc().unwrap();
    assert!(Arc::ptr_eq(&d.blocks["tag"], &other), "the other definition was overwritten");
    let EntityKind::Insert(i) = &d.entity(h).unwrap().kind else { panic!("not an insert") };
    assert_eq!((i.attribs[0].tag.as_str(), i.attribs[0].text.value.as_str()), ("ITEM", "entered"));
}

#[test]
fn battman_edits_the_entry_it_looked_up() {
    let mut s = mismatched();
    let other = s.doc().unwrap().blocks["tag"].clone();
    s.execute("battman", &json!({"name":"TAG","action":"edit","tag":"A","newTag":"ITEM"})).unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert!(Arc::ptr_eq(&blocks["tag"], &other), "the other definition was overwritten");
    assert!(blocks["TAG"].entities.iter().any(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "ITEM")));
}

#[test]
fn attsync_updates_references_of_the_entry_it_looked_up() {
    let mut s = mismatched();
    let h = insert(&mut s, "TAG");
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.block = "TAG".into();
                i.attribs.clear();
            }
        })
        .unwrap();
    s.execute("attsync", &json!({"name":"TAG"})).unwrap();
    assert!(matches!(&s.doc().unwrap().entity(h).unwrap().kind, EntityKind::Insert(i) if i.attribs.len() == 1));
}

#[test]
fn an_array_keeps_its_source_when_the_source_is_renamed() {
    let mut s = siblings();
    s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("arrayrect", &json!({"handles":[h.hex()],"rows":1,"cols":2,"colSpacing":5,"associative":true})).unwrap();
    let key = s.doc().unwrap().blocks.iter().find(|(_, b)| b.array.is_some()).map(|(k, _)| k.clone()).expect("an associative array");
    let array = Arc::make_mut(s.doc_mut().unwrap().blocks.get_mut(&key).unwrap()).array.as_mut().unwrap();
    array.source = "tag".into();
    array.replaced = ["TAG", "tag"].into_iter().enumerate().map(|(i, b)| ReplacedItem { i: i as u32, j: 0, level: 0, block: b.into() }).collect();
    s.execute("rename", &json!({"table":"block","from":"tag","to":"Suite"})).unwrap();
    let array = s.doc().unwrap().blocks[&key].array.as_ref().unwrap();
    assert_eq!(array.source, "Suite");
    assert_eq!(array.replaced.iter().map(|r| r.block.as_str()).collect::<Vec<_>>(), ["TAG", "Suite"]);
}

#[test]
fn refclose_saves_the_edited_spelling_when_it_contains_the_other() {
    let mut s = siblings();
    let inner = insert(&mut s, "TAG");
    s.execute("block", &json!({"name":"tag","handles":[inner.hex()],"keep":"delete"})).unwrap();
    let other = s.doc().unwrap().blocks["TAG"].clone();
    let h = insert(&mut s, "tag");
    s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
    s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
    s.execute("refclose", &json!({"save":true})).unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert!(Arc::ptr_eq(&blocks["TAG"], &other), "the other definition was overwritten");
    assert_eq!(blocks["tag"].entities.len(), 2);
}
