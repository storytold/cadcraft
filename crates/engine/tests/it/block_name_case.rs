use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, EntityKind};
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
