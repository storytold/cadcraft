use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Block, Circle, Drawing, Entity, EntityKind, Handle, RawTag, ReplacedItem, Unknown};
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

/// Make the reference `h` name exactly `block`: INSERT writes the definition's own name.
fn point_at(s: &mut Session, h: cadcraft_engine::doc::Handle, block: &str) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.block = block.into();
            }
        })
        .unwrap();
}

fn circle_in_the_editor(s: &mut Session, block: &str) {
    s.execute("bedit", &json!({"name":block})).unwrap();
    s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
}

/// How many objects `name` has, whose entry and own name must agree.
fn objects(s: &Session, name: &str) -> usize {
    let b = &s.doc().unwrap().blocks[name];
    assert_eq!(b.name, name);
    b.entities.len()
}

#[test]
fn the_block_editor_saves_the_edited_spelling() {
    let mut s = siblings();
    insert(&mut s, "TAG");
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("block", &json!({"name":"tag","handles":[h.hex()],"keep":"delete"})).unwrap();
    circle_in_the_editor(&mut s, "tag");
    s.execute("bclose", &json!({"save":true})).unwrap();
    assert_eq!((objects(&s, "TAG"), objects(&s, "tag")), (0, 2));
}

#[test]
fn saving_a_block_as_one_spelling_keeps_the_other() {
    for (from, to, counts) in [("Suite", "tag", (0, 1, 0)), ("tag", "TAG", (1, 0, 0)), ("tag", "Suite", (0, 0, 1))] {
        let mut s = siblings();
        s.doc_mut().unwrap().blocks.insert("Suite".into(), Arc::new(Block::new("Suite")));
        circle_in_the_editor(&mut s, from);
        s.execute("bsaveas", &json!({"name":to,"replace":true})).unwrap();
        assert_eq!(s.state().unwrap().block_editor(), Some(to));
        // The next save starts from the editor's own table, which must still hold every block.
        s.execute("circle", &json!({"center":[5,0],"radius":1})).unwrap();
        s.execute("bclose", &json!({"save":true})).unwrap();
        let twice = |n| if n == 1 { 2 } else { 0 };
        assert_eq!(
            (objects(&s, "TAG"), objects(&s, "tag"), objects(&s, "Suite")),
            (twice(counts.0), twice(counts.1), twice(counts.2)),
            "{from} saved as {to}"
        );
    }
}

#[test]
fn a_block_description_changes_only_the_named_spelling() {
    let mut s = siblings();
    let set = |s: &mut Session, name: &str| s.execute("blocks.description", &json!({"name":name,"description":"mine"}));
    set(&mut s, "tag").unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert_eq!((blocks["TAG"].description.as_str(), blocks["tag"].description.as_str()), ("", "mine"));
    s.execute("bedit", &json!({"name":"tag"})).unwrap();
    assert!(set(&mut s, "TAG").is_err(), "only the edited block's description can change");
}

#[test]
fn a_description_follows_a_change_of_case_while_its_prompt_waits() {
    let mut s = Session::new();
    s.doc_mut().unwrap().blocks.insert("tag".into(), Arc::new(Block::new("tag")));
    for answer in ["blocks.description", "tag"] {
        s.cmdline(answer).unwrap();
    }
    s.execute("rename", &json!({"table":"block","from":"tag","to":"TAG"})).unwrap();
    assert!(s.running.is_some(), "the prompt still waits");
    s.cmdline("mine").unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert_eq!((blocks["TAG"].description.as_str(), blocks.contains_key("tag")), ("mine", false));
}

#[test]
fn a_description_prompt_offers_the_description_after_a_change_of_case() {
    let mut s = Session::new();
    let mut b = Block::new("tag");
    b.description = "kept".into();
    s.doc_mut().unwrap().blocks.insert("tag".into(), Arc::new(b));
    for answer in ["blocks.description", "tag"] {
        s.cmdline(answer).unwrap();
    }
    s.execute("rename", &json!({"table":"block","from":"tag","to":"TAG"})).unwrap();
    assert_eq!(s.current_prompt().and_then(|p| p.default).as_deref(), Some("kept"));
}

#[test]
fn a_description_never_goes_to_the_other_spelling_when_its_block_is_renamed() {
    let mut s = siblings();
    for answer in ["blocks.description", "tag"] {
        s.cmdline(answer).unwrap();
    }
    s.execute("rename", &json!({"table":"block","from":"tag","to":"Suite"})).unwrap();
    assert!(s.running.is_some(), "the prompt still waits");
    s.cmdline("mine").unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert!(["TAG", "Suite"].iter().all(|n| blocks[*n].description.is_empty()));
    assert!(!blocks.contains_key("tag"));
}

#[test]
fn replacing_one_spelling_can_purge_it_while_the_other_is_used() {
    let mut s = siblings();
    s.doc_mut().unwrap().blocks.insert("Suite".into(), Arc::new(Block::new("Suite")));
    for name in ["TAG", "tag"] {
        insert(&mut s, name);
    }
    let result = s.execute("blockreplace", &json!({"block":"TAG","with":"Suite","purge":true})).unwrap();
    assert_eq!(result["purged"], true);
    let blocks = &s.doc().unwrap().blocks;
    assert!(!blocks.contains_key("TAG") && blocks.contains_key("tag"));
}

#[test]
fn purge_keeps_what_either_spelling_uses() {
    let mut s = siblings();
    for (inner, outer) in [("Upper", "TAG"), ("Lower", "tag")] {
        s.doc_mut().unwrap().blocks.insert(inner.into(), Arc::new(Block::new(inner)));
        let h = insert(&mut s, inner);
        s.execute("block", &json!({"name":outer,"handles":[h.hex()],"keep":"delete"})).unwrap();
        insert(&mut s, outer);
    }
    s.execute("purge", &json!({"type":"blocks"})).unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert!(["TAG", "tag", "Upper", "Lower"].iter().all(|n| blocks.contains_key(*n)), "{:?}", blocks.keys().collect::<Vec<_>>());
}

#[test]
fn tblsearch_finds_the_named_spelling() {
    let mut s = siblings();
    for (asked, found) in [("tag", "tag"), ("TAG", "TAG"), ("Tag", "TAG")] {
        s.cmdline(&format!(r#"(princ (strcat "found:" (cdr (assoc 2 (tblsearch "BLOCK" "{asked}")))))"#)).unwrap();
        assert!(s.log.iter().rev().take(3).any(|m| m.contains(&format!("found:{found}"))), "{asked}: {:?}", s.log);
    }
}

#[test]
fn the_block_editor_treats_the_other_spelling_as_another_block() {
    let mut s = siblings();
    circle_in_the_editor(&mut s, "tag");
    let other = s.state().unwrap().block_edit.as_ref().unwrap().host.doc.blocks["TAG"].clone();
    // Unsaved changes are not carried to another block, nor written over one, without asking.
    assert!(s.execute("bedit", &json!({"name":"TAG"})).is_err());
    assert!(s.execute("bsaveas", &json!({"name":"TAG"})).is_err());
    s.cmdline("bsaveas").unwrap();
    s.cmdline("TAG").unwrap();
    assert!(s.prompt_text().contains("already exists"), "{}", s.prompt_text());
    s.cmdline("No").unwrap();
    s.cmdline("bedit").unwrap();
    s.cmdline("TAG").unwrap();
    assert!(s.prompt_text().contains("Save changes to block \"tag\"?"), "{}", s.prompt_text());
    s.cmdline("Yes").unwrap();
    assert_eq!(s.state().unwrap().block_editor(), Some("TAG"));
    s.execute("bclose", &json!({})).unwrap();
    assert!(Arc::ptr_eq(&s.doc().unwrap().blocks["TAG"], &other));
    assert_eq!(objects(&s, "tag"), 1);
}

#[test]
fn a_block_purged_from_the_editor_table_is_still_saved_as_itself() {
    let mut s = siblings();
    circle_in_the_editor(&mut s, "tag");
    s.doc_mut().unwrap().blocks.remove("tag");
    s.execute("blocks.description", &json!({"description":"mine"})).unwrap();
    s.doc_mut().unwrap().blocks.remove("tag");
    s.execute("bclose", &json!({"save":true})).unwrap();
    assert_eq!((objects(&s, "TAG"), objects(&s, "tag")), (0, 1));
}

#[test]
fn purge_removes_the_spelling_confirmed() {
    let mut s = siblings();
    // The table key says which: the first entry's own name is the other spelling's.
    s.doc_mut().unwrap().blocks.insert("TAG".into(), Arc::new(Block::new("tag")));
    for answer in ["-purge", "blocks", "*", "yes", "no", "yes"] {
        s.cmdline(answer).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let blocks = &s.doc().unwrap().blocks;
    assert!(blocks.contains_key("TAG") && !blocks.contains_key("tag"), "{:?}", blocks.keys().collect::<Vec<_>>());
}

#[test]
fn replacing_a_block_uses_its_table_key() {
    let mut s = siblings();
    // The entries' own names are the other spelling's.
    s.doc_mut().unwrap().blocks.insert("TAG".into(), Arc::new(Block::new("tag")));
    s.doc_mut().unwrap().blocks.insert("Suite".into(), Arc::new(Block::new("suite")));
    s.doc_mut().unwrap().blocks.insert("suite".into(), Arc::new(Block::new("suite")));
    for name in ["TAG", "tag"] {
        let h = insert(&mut s, name);
        point_at(&mut s, h, name);
    }
    let result = s.execute("blockreplace", &json!({"block":"TAG","with":"Suite","purge":true})).unwrap();
    assert_eq!(result, json!({"block":"TAG","with":"Suite","replaced":1,"purged":true}));
    let d = s.doc().unwrap();
    let names: Vec<_> = d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.as_str()) } else { None }).collect();
    assert_eq!(names, ["Suite", "tag"]);
    assert!(!d.blocks.contains_key("TAG") && d.blocks.contains_key("tag"));
}

#[test]
fn refclose_follows_a_rename_of_the_edited_block() {
    let mut s = siblings();
    insert(&mut s, "TAG");
    let h = insert(&mut s, "tag");
    let other = s.doc().unwrap().blocks["TAG"].clone();
    s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
    s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
    s.execute("rename", &json!({"table":"block","from":"tag","to":"Suite"})).unwrap();
    s.execute("refclose", &json!({"save":true})).unwrap();
    assert!(Arc::ptr_eq(&s.doc().unwrap().blocks["TAG"], &other), "the other definition was overwritten");
    assert_eq!(objects(&s, "Suite"), 1);
}

#[test]
fn refclose_never_saves_into_the_other_spelling() {
    // The edited entry's own name is the other spelling's; then it is gone altogether.
    for gone in [false, true] {
        let mut s = siblings();
        s.doc_mut().unwrap().blocks.insert("TAG".into(), Arc::new(Block::new("tag")));
        let h = insert(&mut s, "TAG");
        point_at(&mut s, h, "TAG");
        s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
        s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
        if gone {
            s.doc_mut().unwrap().blocks.remove("TAG");
        }
        assert_eq!(s.execute("refclose", &json!({"save":true})).is_err(), gone);
        let blocks = &s.doc().unwrap().blocks;
        assert_eq!(blocks["tag"].entities.len(), 0);
        assert_eq!(blocks.get("TAG").map(|b| b.entities.len()), (!gone).then_some(1));
    }
}

#[test]
fn changing_the_case_of_the_edited_block_leaves_one_block() {
    let counts = |s: &Session| s.doc().unwrap().blocks.iter().map(|(k, b)| (k.clone(), b.name.clone(), b.entities.len())).collect::<Vec<_>>();
    let one = |k: &str, n: usize| (k.to_string(), k.to_string(), n);
    // Saved, described then saved, saved as a copy, and saved before the rename.
    for step in ["save", "describe", "copy", "bsave"] {
        let mut s = Session::new();
        s.doc_mut().unwrap().blocks.insert("tag".into(), Arc::new(Block::new("tag")));
        circle_in_the_editor(&mut s, "tag");
        if step == "bsave" {
            s.execute("bsave", &json!({})).unwrap();
        }
        s.execute("rename", &json!({"table":"block","from":"tag","to":"TAG"})).unwrap();
        match step {
            "describe" => {
                s.execute("blocks.description", &json!({"description":"mine"})).unwrap();
            }
            "copy" | "bsave" => {
                s.execute("bsaveas", &json!({"name":"Suite"})).unwrap();
            }
            _ => {}
        }
        let recovered = s.state().unwrap().recovery_drawing().unwrap();
        assert_eq!(recovered.blocks.keys().filter(|k| k.eq_ignore_ascii_case("tag")).count(), 1, "{step}");
        s.execute("circle", &json!({"center":[5,0],"radius":1})).unwrap();
        s.execute("bclose", &json!({"save":true})).unwrap();
        let expected = match step {
            "copy" => vec![one("Suite", 2), one("TAG", 0)],
            "bsave" => vec![one("Suite", 2), one("TAG", 1)],
            _ => vec![one("TAG", 2)],
        };
        assert_eq!(counts(&s), expected, "{step}");
        assert_eq!(s.doc().unwrap().blocks["TAG"].description, if step == "describe" { "mine" } else { "" });
    }
}

#[test]
fn one_spelling_can_replace_the_other() {
    let mut s = siblings();
    for name in ["TAG", "tag"] {
        insert(&mut s, name);
    }
    let result = s.execute("blockreplace", &json!({"block":"TAG","with":"tag","purge":true})).unwrap();
    assert_eq!(result, json!({"block":"TAG","with":"tag","replaced":1,"purged":true}));
    assert!(s.execute("blockreplace", &json!({"block":"tag","with":"TAG"})).is_err(), "only one block is left");
}

#[test]
fn the_other_spelling_can_be_redefined_during_refedit() {
    let mut s = siblings();
    let h = insert(&mut s, "tag");
    s.execute("refedit", &json!({"handle":h.hex()})).unwrap();
    for (name, refused) in [("TAG", false), ("tag", true)] {
        let r = s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
        assert_eq!(s.execute("block", &json!({"name":name,"handles":[r["handle"]],"keep":"delete"})).is_err(), refused, "{name}");
    }
    s.execute("refclose", &json!({"save":true})).unwrap();
    assert_eq!((objects(&s, "TAG"), objects(&s, "tag")), (1, 1));
}

#[test]
fn undoing_a_rename_in_the_editor_after_a_save_keeps_every_block() {
    let blocks = |s: &Session| s.doc().unwrap().blocks.iter().map(|(k, b)| (k.clone(), b.name.clone(), b.entities.len())).collect::<Vec<_>>();
    let one = |k: &str, n: usize| (k.to_string(), k.to_string(), n);

    let mut s = siblings();
    circle_in_the_editor(&mut s, "tag");
    s.execute("rename", &json!({"table":"block","from":"TAG","to":"Other"})).unwrap();
    s.execute("bsaveas", &json!({"name":"Suite"})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    s.execute("bclose", &json!({"save":true})).unwrap();
    assert_eq!(blocks(&s), [one("Suite", 1), one("TAG", 0), one("tag", 0)]);

    let mut s = Session::new();
    s.doc_mut().unwrap().blocks.insert("tag".into(), Arc::new(Block::new("tag")));
    circle_in_the_editor(&mut s, "tag");
    s.execute("rename", &json!({"table":"block","from":"tag","to":"TAG"})).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    s.execute("bclose", &json!({"save":true})).unwrap();
    assert_eq!(blocks(&s), [one("tag", 0)]);

    // The block saved over was renamed: undoing that doesn't bring a second one back.
    let mut s = Session::new();
    for name in ["tag", "Suite"] {
        s.doc_mut().unwrap().blocks.insert(name.into(), Arc::new(Block::new(name)));
    }
    circle_in_the_editor(&mut s, "tag");
    s.execute("rename", &json!({"table":"block","from":"Suite","to":"SUITE"})).unwrap();
    s.execute("bsaveas", &json!({"name":"SUITE","replace":true})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    s.execute("bclose", &json!({"save":true})).unwrap();
    assert_eq!(blocks(&s), [one("SUITE", 1), one("tag", 0)]);
}

#[test]
fn refedit_opens_the_nested_spelling_named() {
    let mut s = siblings();
    let hs = ["TAG", "tag"].map(|name| insert(&mut s, name).hex());
    s.execute("block", &json!({"name":"Room","handles":hs,"keep":"delete"})).unwrap();
    let h = insert(&mut s, "Room");
    s.execute("refedit", &json!({"handle":h.hex(),"nested":"tag"})).unwrap();
    assert_eq!(s.doc().unwrap().refedit.as_ref().unwrap().block, "tag");
}

fn circle(s: &mut Session) {
    s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
}

#[test]
fn block_editor_saves_into_the_entry_it_opened() {
    let mut s = mismatched();
    let other = s.doc().unwrap().blocks["tag"].clone();
    s.execute("bedit", &json!({"name":"TAG"})).unwrap();
    for saved in [2, 3] {
        circle(&mut s);
        s.execute("bsave", &json!({})).unwrap();
        let host = &s.state().unwrap().block_edit.as_ref().unwrap().host.doc;
        assert!(Arc::ptr_eq(&host.blocks["tag"], &other), "the other definition was overwritten");
        assert_eq!(host.blocks["TAG"].entities.len(), saved);
    }
    circle(&mut s);
    let recovered = s.state().unwrap().recovery_drawing().unwrap();
    assert!(Arc::ptr_eq(&recovered.blocks["tag"], &other), "recovery overwrote the other definition");
    assert_eq!(recovered.blocks["TAG"].entities.len(), 4);
    s.execute("bclose", &json!({"save":true})).unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert!(Arc::ptr_eq(&blocks["tag"], &other));
    assert_eq!(blocks["TAG"].entities.len(), 4);
}

#[test]
fn bedit_switches_to_the_other_spelling() {
    let mut s = mismatched();
    s.execute("bedit", &json!({"name":"TAG"})).unwrap();
    let r = s.execute("bedit", &json!({"name":"tag"})).unwrap();
    assert_eq!(r["block"], "tag");
}

#[test]
fn bsaveas_the_other_spelling_is_a_separate_existing_block() {
    let mut s = mismatched();
    s.execute("bedit", &json!({"name":"TAG"})).unwrap();
    circle(&mut s);
    s.execute("bsave", &json!({})).unwrap();
    circle(&mut s);
    assert!(s.execute("bsaveas", &json!({"name":"tag"})).is_err(), "saved over the other spelling without `replace`");
    s.execute("bsaveas", &json!({"name":"tag","replace":true})).unwrap();
    s.execute("bclose", &json!({"save":false})).unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert_eq!(blocks["TAG"].entities.len(), 2, "the edited entry lost its saved definition");
    assert_eq!(blocks["tag"].entities.len(), 3);
    assert_eq!(blocks["tag"].name, "tag");
}

#[test]
fn bsaveas_typed_as_the_other_spelling_asks_before_redefining_it() {
    let mut s = siblings();
    let other = s.doc().unwrap().blocks["tag"].clone();
    s.execute("bedit", &json!({"name":"TAG"})).unwrap();
    circle(&mut s);
    s.script("BSAVEAS\ntag\n").unwrap();
    assert!(s.prompt_text().contains("Redefine"), "{}", s.prompt_text());
    s.script("No\n").unwrap();
    let host = &s.state().unwrap().block_edit.as_ref().unwrap().host.doc;
    assert!(Arc::ptr_eq(&host.blocks["tag"], &other));
    s.script("BSAVEAS\ntag\nYes\n").unwrap();
    let host = &s.state().unwrap().block_edit.as_ref().unwrap().host.doc;
    assert_eq!((host.blocks["tag"].name.as_str(), host.blocks["tag"].entities.len()), ("tag", 1));
    assert!(host.blocks["TAG"].entities.is_empty());
}

#[test]
fn bsaveas_a_new_name_keeps_the_other_spelling() {
    let mut s = siblings();
    s.execute("bedit", &json!({"name":"TAG"})).unwrap();
    circle(&mut s);
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    let saved = s.doc().unwrap().blocks["TAG"].clone();
    s.execute("bedit", &json!({"name":"tag"})).unwrap();
    circle(&mut s);
    circle(&mut s);
    s.execute("bsaveas", &json!({"name":"Suite"})).unwrap();
    s.execute("bclose", &json!({"save":false})).unwrap();
    let blocks = &s.doc().unwrap().blocks;
    assert!(Arc::ptr_eq(&blocks["TAG"], &saved), "the other spelling took the edited block's definition");
    assert!(blocks["tag"].entities.is_empty());
    assert_eq!(blocks["Suite"].entities.len(), 2);
}

#[test]
fn block_editor_saves_a_block_containing_the_other_spelling_but_not_itself() {
    let mut s = siblings();
    s.execute("bedit", &json!({"name":"tag"})).unwrap();
    insert(&mut s, "TAG");
    s.execute("bsave", &json!({})).unwrap();
    insert(&mut s, "tag");
    assert!(s.execute("bsave", &json!({})).is_err(), "a block saved containing itself");
}

#[test]
fn bsaveas_checks_for_loops_through_the_saved_source() {
    let mut s = siblings();
    s.execute("bedit", &json!({"name":"TAG"})).unwrap();
    insert(&mut s, "TAG");
    s.execute("bsaveas", &json!({"name":"tag","replace":true})).unwrap();
    s.execute("bclose", &json!({"save":false})).unwrap();

    let mut s = siblings();
    s.execute("bedit", &json!({"name":"TAG"})).unwrap();
    let inner = insert(&mut s, "tag");
    s.execute("bsave", &json!({})).unwrap();
    s.execute("erase", &json!({"handles":[inner.hex()]})).unwrap();
    insert(&mut s, "TAG");
    assert!(s.execute("bsaveas", &json!({"name":"tag","replace":true})).is_err(), "saved TAG -> tag -> TAG");
}

fn disc(radius: f64) -> Entity {
    Entity::new(Handle(0), EntityKind::Circle(Circle { center: Vec3::ZERO, radius }))
}

fn reference(block: &str) -> Entity {
    Entity::new(Handle(0), EntityKind::Insert(serde_json::from_value(json!({"block":block,"insert":[0,0,0]})).unwrap()))
}

/// A dimension CADCraft keeps as it was read, whose picture is `block`.
fn kept_dimension(block: &str) -> Entity {
    let tag = |code, value: &str| RawTag { code, value: value.into() };
    let tags = vec![tag(100, "AcDbEntity"), tag(100, "AcDbDimension"), tag(2, block), tag(100, "AcDbArcDimension")];
    Entity::new(Handle(0), EntityKind::Unknown(Unknown { dxf_type: "ARC_DIMENSION".into(), tags, graphics: Vec::new() }))
}

/// A drawing of blocks `TAG` (a small circle), `tag` (a large one and block `Deep`), `Asm` (both) and `Large` (only
/// `tag`), with a reference to `Asm`.
fn library() -> Drawing {
    let mut d = Drawing::new_metric();
    let asm = vec![reference("TAG"), reference("tag")];
    let blocks = [
        ("TAG", vec![disc(1.0)]),
        ("tag", vec![disc(7.0), reference("Deep")]),
        ("Deep", vec![disc(3.0)]),
        ("Asm", asm),
        ("Large", vec![reference("tag")]),
    ];
    for (name, ents) in blocks {
        let mut b = Block::new(name);
        for mut e in ents {
            e.handle = d.new_handle();
            b.entities.push(e);
        }
        d.blocks.insert(name.into(), Arc::new(b));
    }
    let mut e = reference("Asm");
    e.handle = d.new_handle();
    d.model.push(e);
    d
}

fn references(d: &Drawing, block: &str) -> Vec<String> {
    let inserts = d.block(block).unwrap().entities.iter();
    inserts.filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.clone()) } else { None }).collect()
}

fn radius(d: &Drawing, block: &str) -> f64 {
    let mut ents = d.block(block).unwrap().entities.iter();
    ents.find_map(|e| if let EntityKind::Circle(c) = &e.kind { Some(c.radius) } else { None }).unwrap()
}

/// `Asm` still draws both circles, and the block nested only in the large one is there.
fn assert_both_drawn(d: &Drawing, how: &str) -> String {
    let refs = references(d, "Asm");
    let radii: Vec<f64> = refs.iter().map(|b| radius(d, b)).collect();
    assert_eq!(radii, [1.0, 7.0], "{how}: {refs:?}");
    assert_eq!(references(d, &refs[1]), ["Deep"], "{how}");
    assert_eq!(radius(d, "Deep"), 3.0, "{how}");
    refs[1].clone()
}

#[test]
fn both_spellings_of_another_drawing_arrive_and_survive_a_dwg_file() {
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    cadcraft_io::dwg_worker::allow_in_process();
    crate::refedit_xref::hooks();
    let temp = crate::temp_dir::TempDir::new("block-name-case");
    let path = temp.file("library.dxf", cadcraft_io::write(&library(), "library.dxf").unwrap());
    for (cmd, params) in [
        ("import", json!({"path":path})),
        ("insert", json!({"name":"Part","file":path,"at":[0,0]})),
        ("blocklibimport", json!({"path":path,"block":"Asm"})),
        ("pasteclip", json!({"at":[0,0]})),
    ] {
        let mut s = Session::new();
        if cmd == "pasteclip" {
            s.open_drawing(library(), "library", None);
            let h = s.doc().unwrap().model.iter().next().unwrap().handle;
            s.execute("copyclip", &json!({"handles":[h.hex()]})).unwrap();
            s.open_drawing(Drawing::new_metric(), "host", None);
        }
        s.execute(cmd, &params).unwrap();
        let d = s.doc().unwrap();
        let name = assert_both_drawn(d, cmd);
        assert!(s.log.iter().any(|m| m.contains("\"tag\"") && m.contains(&format!("\"{name}\""))), "{cmd}: {:?}", s.log);
        let bytes = cadcraft_io::write(d, "out.dwg").unwrap();
        assert_both_drawn(&cadcraft_io::read(&bytes, "out.dwg").unwrap(), &format!("{cmd}, saved"));
    }
}

#[test]
fn pasting_case_variants_does_not_supply_an_unrelated_missing_block() {
    for incoming in [false, true] {
        let (mut src, mut host) = (library(), Drawing::new_metric());
        let d = if incoming { &mut src } else { &mut host };
        let mut waiting = reference("TAG_2");
        waiting.handle = d.new_handle();
        d.model.push(waiting);
        let mut s = Session::new();
        s.open_drawing(src, "library", None);
        let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        s.execute("copyclip", &json!({"handles":handles})).unwrap();
        s.open_drawing(host, "host", None);
        s.execute("pasteorig", &json!({})).unwrap();
        let d = s.doc().unwrap();
        assert_both_drawn(d, "pasteorig");
        assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "TAG_2")));
        assert!(d.block("TAG_2").is_none(), "incoming={incoming}");
    }
}

#[test]
fn pasting_case_variants_leaves_current_arrowheads_missing() {
    use cadcraft_doc::HVal;

    let mut s = Session::new();
    let mut src = library();
    src.header.set("DIMBLK1", HVal::Str("TAG_3".into()));
    src.header.set("DIMBLK2", HVal::Str("TAG_4".into()));
    s.open_drawing(src, "library", None);
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("copyclip", &json!({"handles":[h.hex()]})).unwrap();
    let mut host = Drawing::new_metric();
    host.header.set("DIMBLK", HVal::Str("TAG_2".into()));
    host.header.set("DIMLDRBLK", HVal::Str("TAG_5".into()));
    s.open_drawing(host, "host", None);
    s.execute("pasteorig", &json!({})).unwrap();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[10,0],"at":[5,3]})).unwrap();
    let d = s.doc().unwrap();
    assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Dimension(dm)
        if dm.overrides["arrowBlock"] == "TAG_2" && dm.overrides["leaderArrowBlock"] == "TAG_5")));

    let bytes = cadcraft_io::write(d, "out.dxf").unwrap();
    let saved = cadcraft_io::read(&bytes, "out.dxf").unwrap();
    assert!(saved.model.iter().any(|e| matches!(&e.kind, EntityKind::Dimension(_))));
    for drawing in [&saved, d] {
        let name = assert_both_drawn(drawing, "pasteorig");
        for missing in ["TAG_2", "TAG_3", "TAG_4", "TAG_5"] {
            assert!(drawing.block(missing).is_none(), "{name} supplied {missing}");
        }
    }
}

#[test]
fn a_pasted_block_takes_no_name_that_is_only_referenced() {
    // Pastes beside a reference to the missing block `name`, and returns the pasted block's name.
    let paste = |incoming: bool, name: &str| {
        let (mut src, mut host) = (library(), Drawing::new_metric());
        let d = if incoming { &mut src } else { &mut host };
        let mut waiting = reference(name);
        waiting.handle = d.new_handle();
        d.model.push(waiting);
        let mut s = Session::new();
        s.open_drawing(src, "library", None);
        let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        s.execute("copyclip", &json!({"handles":handles})).unwrap();
        s.open_drawing(host, "host", None);
        s.execute("pasteblock", &json!({"at":[0,0]})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.block(name).is_none(), "incoming={incoming}: {name} was supplied");
        d.blocks.keys().find(|n| n.starts_with("A$C")).unwrap().clone()
    };
    for incoming in [false, true] {
        // The same paste with the reference naming what the pasted block would be called.
        let usual = paste(incoming, "MISSING");
        assert_ne!(paste(incoming, &usual.to_ascii_lowercase()), usual);
    }
}

/// A dimension kept as it was read names its picture too, whose name can be another spelling of a block that
/// comes along.
#[test]
fn a_kept_dimension_brings_its_own_picture() {
    crate::refedit_xref::hooks();
    let mut src = library();
    let part = Block::new("Part");
    for (name, ents) in [("*D1", vec![disc(1.0)]), ("*d1", vec![disc(7.0)]), ("Part", vec![kept_dimension("*D1"), reference("*d1")])] {
        let mut b = Block { name: name.into(), ..part.clone() };
        for mut e in ents {
            e.handle = src.new_handle();
            b.entities.push(e);
        }
        src.blocks.insert(name.into(), Arc::new(b));
    }
    let mut s = Session::new();
    s.open_drawing(src, "library", None);
    let h = insert(&mut s, "Part");
    s.execute("copyclip", &json!({"handles":[h.hex()]})).unwrap();
    s.open_drawing(Drawing::new_metric(), "host", None);
    s.execute("pasteclip", &json!({"at":[0,0]})).unwrap();
    let d = s.doc().unwrap();
    let pictures = d.block("Part").unwrap().entities.iter().filter_map(|e| match &e.kind {
        EntityKind::Unknown(u) => u.dimension_block(),
        EntityKind::Insert(i) => Some(i.block.as_str()),
        _ => None,
    });
    assert_eq!(pictures.map(|b| radius(d, b)).collect::<Vec<_>>(), [1.0, 7.0]);
}

/// Only what is asked for comes along: a spelling that is not needed renames nothing.
#[test]
fn a_spelling_that_comes_alone_keeps_its_name() {
    crate::refedit_xref::hooks();
    let temp = crate::temp_dir::TempDir::new("block-name-case-alone");
    let path = temp.file("library.dxf", cadcraft_io::write(&library(), "library.dxf").unwrap());
    let mut s = Session::new();
    s.execute("blocklibimport", &json!({"path":path,"block":"Large"})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(references(d, "Large"), ["tag"]);
    assert_eq!(radius(d, "tag"), 7.0);
    assert!(!d.blocks.contains_key("TAG"));

    s.open_drawing(library(), "library", None);
    let h = insert(&mut s, "tag");
    s.execute("copyclip", &json!({"handles":[h.hex()]})).unwrap();
    s.open_drawing(Drawing::new_metric(), "host", None);
    s.execute("pasteclip", &json!({"at":[0,0]})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(radius(d, "tag"), 7.0);
    assert!(!d.blocks.contains_key("TAG"));
}

/// The sheet of a template shows `tag`; `TAG`, which its model space draws, stays behind.
#[test]
fn a_sheet_brings_only_the_spelling_it_shows() {
    crate::refedit_xref::hooks();
    let mut src = library();
    let mut e = reference("Large");
    e.handle = src.new_handle();
    src.layouts[0].entities.push(e);
    let sheet = src.layouts[0].name.clone();
    let temp = crate::temp_dir::TempDir::new("block-name-case-sheet");
    let path = temp.file("sheet.dxf", cadcraft_io::write(&src, "sheet.dxf").unwrap());
    let mut s = Session::new();
    let r = s.execute("layout.template", &json!({"path":path,"layouts":[sheet]})).unwrap();
    assert_eq!(r["notes"], json!([]));
    let d = s.doc().unwrap();
    assert_eq!(references(d, "Large"), ["tag"]);
    assert_eq!(radius(d, "tag"), 7.0);
    assert!(!d.blocks.contains_key("TAG"));
}

/// The block picked from a library is one spelling, a block inside it the other.
#[test]
fn a_picked_block_can_hold_the_other_spelling() {
    crate::refedit_xref::hooks();
    let mut src = library();
    let mut b = (*src.blocks["tag"]).clone();
    let mut e = reference("TAG");
    e.handle = src.new_handle();
    b.entities.push(e);
    src.blocks.insert("tag".into(), Arc::new(b));
    let temp = crate::temp_dir::TempDir::new("block-name-case-picked");
    let path = temp.file("library.dxf", cadcraft_io::write(&src, "library.dxf").unwrap());
    let mut s = Session::new();
    s.execute("blocklibimport", &json!({"path":path,"block":"tag"})).unwrap();
    let d = s.doc().unwrap();
    let refs = references(d, "tag");
    assert_eq!(radius(d, "tag"), 7.0);
    assert_eq!(radius(d, &refs[1]), 1.0, "{refs:?}");
}

/// An xref's new name is not one before the `|` of a block that comes along, or of a style here:
/// unloading or detaching the xref would take those for its own.
#[test]
fn an_xref_never_takes_what_is_not_its_own() {
    crate::refedit_xref::hooks();
    let mut src = Drawing::new_metric();
    for (name, path) in [("SITE", None), ("site", Some("missing.dwg")), ("site_2|Door", None)] {
        let mut b = Block { xref_path: path.map(Into::into), ..Block::new(name) };
        if path.is_none() {
            let mut e = disc(1.0);
            e.handle = src.new_handle();
            b.entities.push(e);
        }
        src.blocks.insert(name.into(), Arc::new(b));
        let mut e = reference(name);
        e.handle = src.new_handle();
        src.model.push(e);
    }
    let mut host = Drawing::new_metric();
    host.text_styles.push(cadcraft_engine::doc::TextStyle { name: "site_3|Notes".into(), ..Default::default() });
    let mut s = Session::new();
    s.open_drawing(src, "library", None);
    let handles: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("copyclip", &json!({"handles":handles})).unwrap();
    s.open_drawing(host, "host", None);
    s.execute("pasteclip", &json!({"at":[0,0]})).unwrap();
    let xref = s.doc().unwrap().blocks.values().find(|b| b.xref_path.is_some()).unwrap().name.clone();
    s.execute("-xref", &json!({"option":"detach","names":xref})).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(radius(d, "site_2|Door"), 1.0, "{xref}");
    assert!(d.text_styles.iter().any(|t| t.name == "site_3|Notes"), "{xref}");
}

/// The same for a layer that comes along with the sheet of a template.
#[test]
fn an_xref_of_a_template_never_takes_a_layer_that_comes_along() {
    crate::refedit_xref::hooks();
    let mut src = Drawing::new_metric();
    for (name, path) in [("SITE", "a/missing.dwg"), ("site", "b/missing.dwg")] {
        src.blocks.insert(name.into(), Arc::new(Block { xref_path: Some(path.into()), ..Block::new(name) }));
    }
    src.layers.push(cadcraft_engine::doc::Layer { name: "site_2|Walls".into(), ..Default::default() });
    let mut wall = disc(2.0);
    wall.common.layer = "site_2|Walls".into();
    for mut e in [reference("SITE"), reference("site"), wall] {
        e.handle = src.new_handle();
        src.layouts[0].entities.push(e);
    }
    let sheet = src.layouts[0].name.clone();
    let temp = crate::temp_dir::TempDir::new("block-name-case-prefix");
    let path = temp.file("sheet.dxf", cadcraft_io::write(&src, "sheet.dxf").unwrap());
    let mut s = Session::new();
    s.execute("layout.template", &json!({"path":path,"layouts":[sheet]})).unwrap();
    let xref = s.doc().unwrap().blocks.values().find(|b| b.xref_path.is_some() && b.name != "SITE").unwrap().name.clone();
    s.execute("-xref", &json!({"option":"detach","names":xref})).unwrap();
    assert!(s.doc().unwrap().layer("site_2|Walls").is_some(), "{xref}");
}
