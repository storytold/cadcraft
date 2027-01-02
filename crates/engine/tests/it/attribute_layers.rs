//! A block attribute can sit on a layer of its own: renaming that layer moves it and LAYDEL deletes
//! it, on block references in model space, layouts and block definitions and in a multileader's
//! block content (#4668).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Attrib, Drawing, EntityKind, Handle};
use serde_json::json;

fn handle(v: &serde_json::Value) -> Handle {
    Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap()
}

/// Insert "Part" and put its attributes on their layers: OWN on layer TAGS itself (spelled in
/// another case, as a file can), STAY and OVER on KEEP, FOLLOW on its definition's.
fn part(s: &mut Session, x: f64) -> Handle {
    let h = handle(&s.execute("insert", &json!({ "name": "Part", "at": [x, 0] })).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                for a in &mut i.attribs {
                    a.props.layer = match a.tag.as_str() {
                        "OWN" => Some("tags".into()),
                        "FOLLOW" => None,
                        _ => Some("KEEP".into()),
                    };
                }
            }
        })
        .unwrap();
    h
}

/// Block "Part" with attributes OWN and STAY defined on layer 0 and, with `defs_on_tags`, FOLLOW and
/// OVER defined on layer TAGS. References to it in model space, in Layout1 and nested in "Assy".
fn drawing(defs_on_tags: bool) -> Session {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "TAGS", "color": 3 })).unwrap();
    s.execute("layer.new", &json!({ "name": "KEEP" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let on_tags: &[&str] = if defs_on_tags { &["FOLLOW", "OVER"] } else { &[] };
    for (layer, tags) in [("0", ["OWN", "STAY"].as_slice()), ("TAGS", on_tags)] {
        s.execute("layer.current", &json!({ "name": layer })).unwrap();
        for tag in tags {
            s.execute("attdef", &json!({ "tag": tag, "at": [0, 1], "default": "v" })).unwrap();
        }
    }
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.execute("block", &json!({ "name": "Part", "base": [0, 0], "keep": "delete" })).unwrap();
    let nested = part(&mut s, 0.0);
    s.execute("block", &json!({ "name": "Assy", "base": [0, 0], "handles": [nested.hex()], "keep": "delete" })).unwrap();
    part(&mut s, 20.0);
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    part(&mut s, 0.0);
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s
}

/// A multileader whose block content is "Part", with the attributes of the model space reference.
fn add_multileader(s: &mut Session) {
    let attribs = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) if i.block == "Part" => Some(i.attribs.clone()),
            _ => None,
        })
        .unwrap();
    let h = handle(&s.execute("mleader", &json!({ "points": [[0, 0], [10, 5]], "block": "Part" })).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind {
                m.block.as_mut().unwrap().attribs = attribs;
            }
        })
        .unwrap();
}

/// The attributes of every reference: model space, layouts and block definitions.
fn attribs(d: &Drawing) -> Vec<Attrib> {
    let ents = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    ents.flat_map(|e| match &e.kind {
        EntityKind::Insert(i) => i.attribs.clone(),
        EntityKind::MLeader(m) => m.block.as_ref().map_or_else(Vec::new, |b| b.attribs.clone()),
        _ => Vec::new(),
    })
    .collect()
}

/// The layers of the attributes tagged `tag`, one per reference.
fn layers_of(d: &Drawing, tag: &str) -> Vec<Option<String>> {
    attribs(d).into_iter().filter(|a| a.tag == tag).map(|a| a.props.layer).collect()
}

#[test]
fn renaming_a_layer_moves_the_attributes_on_it() {
    type Rename = fn(&mut Session);
    let ways: [(&str, Rename); 4] = [
        ("rename", |s| drop(s.execute("rename", &json!({ "table": "layer", "from": "TAGS", "to": "LABELS" })).unwrap())),
        ("layer.set", |s| drop(s.execute("layer.set", &json!({ "name": "TAGS", "newName": "LABELS" })).unwrap())),
        ("-RENAME", |s| s.script("-RENAME LA TAGS\nLABELS\n").unwrap()),
        ("-LAYER", |s| s.script("-LAYER R TAGS\nLABELS\n\n").unwrap()),
    ];
    for (way, rename) in ways {
        let mut s = drawing(true);
        add_multileader(&mut s);
        let before = attribs(s.doc().unwrap());
        let undo = s.state().unwrap().undo.len();
        rename(&mut s);
        let d = s.doc().unwrap();
        assert_eq!(layers_of(d, "OWN"), vec![Some("LABELS".to_string()); 4], "{way}");
        assert_eq!(layers_of(d, "STAY"), vec![Some("KEEP".to_string()); 4], "{way}");
        assert_eq!(layers_of(d, "FOLLOW"), vec![None; 4], "{way}: still the definition's");
        assert_eq!(s.state().unwrap().undo.len(), undo + 1, "{way}: one undo step");
        s.undo().unwrap();
        assert_eq!(attribs(s.doc().unwrap()), before, "{way}");
    }
}

#[test]
fn laydel_deletes_the_attributes_on_the_layer() {
    for typed in [false, true] {
        let mut s = drawing(true);
        add_multileader(&mut s);
        // A reference that is itself on the layer goes as an object, attributes and all.
        let gone = part(&mut s, 40.0);
        s.execute("properties.set", &json!({ "handles": [gone.hex()], "layer": "TAGS" })).unwrap();
        let before = s.doc().unwrap().clone();
        let undo = s.state().unwrap().undo.len();
        if typed {
            s.script("LAYDEL\nN\nTAGS\n\nY\n").unwrap();
            assert!(s.running.is_none(), "{}", s.prompt_text());
            assert!(s.log.iter().any(|l| l.contains("plus 8 attributes")), "{:?}", s.log);
        } else {
            let r = s.execute("laydel", &json!({ "names": ["TAGS"] })).unwrap();
            // OWN and FOLLOW of the four references that stay; the two definitions and the
            // reference on the layer are objects.
            assert_eq!((r["erased"].as_u64(), r["erasedAttributes"].as_u64()), (Some(3), Some(8)), "{r}");
        }
        let d = s.doc().unwrap();
        assert!(d.layer("TAGS").is_none() && d.entity(gone).is_none(), "typed: {typed}");
        assert!(layers_of(d, "OWN").is_empty() && layers_of(d, "FOLLOW").is_empty(), "typed: {typed}");
        for tag in ["STAY", "OVER"] {
            assert_eq!(layers_of(d, tag), vec![Some("KEEP".to_string()); 4], "typed: {typed}, {tag}");
        }
        assert_eq!(s.state().unwrap().undo.len(), undo + 1, "one undo step");
        s.undo().unwrap();
        assert!(*s.doc().unwrap() == before, "typed: {typed}");
    }
}

/// REFEDIT open on a reference to "Assy", in which "Part" is nested; with `released`, REFSET has
/// taken the nested reference out of the edit again. No other reference holds an attribute: a command
/// that changes an object outside the working set is refused.
fn assy_edited_in_place(released: bool) -> Session {
    let mut s = drawing(true);
    for layout in ["Layout1", "Model"] {
        s.execute("layout.set", &json!({ "name": layout })).unwrap();
        s.execute("selectall", &json!({})).unwrap();
        s.execute("erase", &json!({})).unwrap();
    }
    assert_eq!(layers_of(s.doc().unwrap(), "OWN").len(), 1, "only the one in Assy");
    let assy = handle(&s.execute("insert", &json!({ "name": "Assy", "at": [60, 0] })).unwrap());
    let r = s.execute("refedit", &json!({ "handle": assy.hex() })).unwrap();
    assert_eq!(r["working"].as_array().unwrap().len(), 1, "{r}");
    if released {
        s.execute("refset", &json!({ "remove": r["working"] })).unwrap();
        assert_eq!(s.doc().unwrap().refedit.as_ref().unwrap().released.len(), 1);
    }
    s
}

#[test]
fn laydel_in_refedit_deletes_a_nested_references_attributes_and_counts_them_once() {
    for (released, save) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut s = assy_edited_in_place(released);
        let r = s.execute("laydel", &json!({ "names": ["TAGS"] })).unwrap();
        s.execute("refclose", &json!({ "save": save })).unwrap();
        let d = s.doc().unwrap();
        let case = format!("released: {released}, save: {save}");
        assert_eq!(layers_of(d, "STAY"), vec![Some("KEEP".to_string())], "{case}");
        assert!(layers_of(d, "OWN").is_empty() && layers_of(d, "FOLLOW").is_empty(), "{case}: {:?}", attribs(d));
        assert_eq!(r["erasedAttributes"].as_u64(), Some(2), "{case}: OWN and FOLLOW, once, {r}");
    }
}

#[test]
fn renaming_a_layer_in_refedit_moves_a_nested_references_attributes() {
    for (released, save) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut s = assy_edited_in_place(released);
        s.execute("layer.set", &json!({ "name": "TAGS", "newName": "LABELS" })).unwrap();
        s.execute("refclose", &json!({ "save": save })).unwrap();
        let own = layers_of(s.doc().unwrap(), "OWN");
        assert_eq!(own, vec![Some("LABELS".to_string())], "released: {released}, save: {save}");
    }
}

#[test]
fn laydel_counts_a_reference_on_the_layer_once() {
    let mut s = drawing(false);
    // A reference on TAGS whose attributes have no layer of their own, their definitions on
    // layer 0: they are the reference's and go with it.
    let gone = part(&mut s, 40.0);
    s.doc_mut()
        .unwrap()
        .modify_entity(gone, |e| {
            e.common.layer = "TAGS".into();
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs.iter_mut().for_each(|a| a.props.layer = None);
            }
        })
        .unwrap();
    let r = s.execute("laydel", &json!({ "names": ["TAGS"] })).unwrap();
    // The reference is the one object; only OWN of the three references that stay is counted.
    assert_eq!((r["erased"].as_u64(), r["erasedAttributes"].as_u64()), (Some(1), Some(3)), "{r}");
    assert_eq!(layers_of(s.doc().unwrap(), "STAY"), vec![Some("KEEP".to_string()); 3]);
}

#[test]
fn saved_and_purged_drawings_have_no_attribute_on_the_old_layer() {
    cadcraft_io::dwg_worker::allow_in_process();
    for (command, params, own) in [
        ("rename", json!({ "table": "layer", "from": "TAGS", "to": "LABELS" }), vec![Some("LABELS".to_string()); 3]),
        ("laydel", json!({ "names": ["TAGS"] }), Vec::new()),
    ] {
        let mut s = drawing(false);
        s.execute(command, &params).unwrap();
        // Only the attributes are on the renamed layer: PURGE keeps it for them.
        s.execute("purge", &json!({ "type": "layers" })).unwrap();
        assert_eq!(s.doc().unwrap().layer("LABELS").is_some(), command == "rename", "{command}");
        for file in ["out.dxf", "out.dwg"] {
            let back = cadcraft_io::read(&cadcraft_io::write(s.doc().unwrap(), file).unwrap(), file).unwrap();
            assert!(back.layer("TAGS").is_none(), "{command} {file}");
            assert_eq!(layers_of(&back, "OWN"), own, "{command} {file}");
            assert_eq!(layers_of(&back, "STAY"), vec![Some("KEEP".to_string()); 3], "{command} {file}");
        }
    }
}

/// Block "Part" nested in "Assy", its values following their definitions except OWN, which names
/// TAGS itself. BEDIT "Part" then has, unsaved, BACK moved onto TAGS and AWAY off it; BOTH stays
/// on TAGS.
fn edited_part() -> Session {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "TAGS" })).unwrap();
    s.execute("layer.new", &json!({ "name": "KEEP" })).unwrap();
    for (layer, tag) in [("KEEP", "BACK"), ("TAGS", "AWAY"), ("TAGS", "BOTH"), ("KEEP", "OWN")] {
        s.execute("layer.current", &json!({ "name": layer })).unwrap();
        s.execute("attdef", &json!({ "tag": tag, "at": [0, 1], "default": "v" })).unwrap();
    }
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("selectall", &json!({})).unwrap();
    s.execute("block", &json!({ "name": "Part", "base": [0, 0], "keep": "delete" })).unwrap();
    let nested = handle(&s.execute("insert", &json!({ "name": "Part", "at": [0, 0] })).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(nested, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                for a in &mut i.attribs {
                    a.props.layer = (a.tag == "OWN").then(|| "TAGS".into());
                    a.text.value = format!("{} entered", a.tag);
                }
            }
        })
        .unwrap();
    s.execute("block", &json!({ "name": "Assy", "base": [0, 0], "handles": [nested.hex()], "keep": "delete" })).unwrap();
    s.execute("bedit", &json!({ "name": "Part" })).unwrap();
    move_def(&mut s, "BACK", "TAGS");
    move_def(&mut s, "AWAY", "KEEP");
    s
}

/// Put the attribute definition `tag` of the Block Editor's model space on `layer`.
fn move_def(s: &mut Session, tag: &str, layer: &str) {
    let h = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == tag)).unwrap().handle;
    s.execute("properties.set", &json!({ "handles": [h.hex()], "layer": layer })).unwrap();
}

/// The values the reference nested in "Assy" holds: tag, text and own layer, by tag.
fn nested_values(s: &Session) -> Vec<(String, String, Option<String>)> {
    let mut out: Vec<_> = s.doc().unwrap().blocks["Assy"]
        .entities
        .iter()
        .flat_map(|e| match &e.kind {
            EntityKind::Insert(i) => i.attribs.clone(),
            _ => Vec::new(),
        })
        .map(|a| (a.tag, a.text.value, a.props.layer))
        .collect();
    out.sort();
    out
}

/// What [`nested_values`] gives for values left as entered, with no layer of their own.
fn entered(tags: &[&str]) -> Vec<(String, String, Option<String>)> {
    tags.iter().map(|t| (t.to_string(), format!("{t} entered"), None)).collect()
}

#[test]
fn laydel_in_the_block_editor_keeps_a_value_either_definition_has_off_the_layer() {
    for save in ["bsave", "bsaveas"] {
        let mut s = edited_part();
        let r = s.execute("laydel", &json!({ "names": ["TAGS"] })).unwrap();
        // BOTH, on the layer in both definitions, and OWN, on it by itself.
        assert_eq!(r["erasedAttributes"].as_u64(), Some(2), "{save}: {r}");
        let params = if save == "bsaveas" { json!({ "name": "Copy" }) } else { json!({}) };
        s.execute(save, &params).unwrap();
        s.execute("bclose", &json!({})).unwrap();
        // The reference still holds the values of BACK and AWAY, with no layer of their own.
        assert_eq!(nested_values(&s), entered(&["AWAY", "BACK"]), "{save}");
        let d = s.doc().unwrap();
        assert!(d.layer("TAGS").is_none(), "{save}");
        // Nothing refers to the deleted layer, the definition BSAVEAS keeps included.
        let mut objects =
            d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
        assert!(objects.all(|e| e.common.layer != "TAGS"), "{save}");
        assert!(attribs(d).iter().all(|a| a.props.layer.as_deref() != Some("TAGS")), "{save}");
    }
}

#[test]
fn laydel_in_the_block_editor_asks_the_definition_as_last_saved() {
    let mut s = edited_part();
    s.execute("bsave", &json!({})).unwrap();
    // Unsaved again: AWAY back onto the layer it was saved off, BACK off the one it was saved on.
    move_def(&mut s, "AWAY", "TAGS");
    move_def(&mut s, "BACK", "KEEP");
    let r = s.execute("laydel", &json!({ "names": ["TAGS"] })).unwrap();
    assert_eq!(r["erasedAttributes"].as_u64(), Some(2), "{r}");
    assert_eq!(nested_values(&s), entered(&["AWAY", "BACK"]));
}

/// Define block `name` with one attribute, ID, on layer `layer`.
fn block_with_id(s: &mut Session, name: &str, layer: &str) {
    s.execute("layer.current", &json!({ "name": layer })).unwrap();
    let def = handle(&s.execute("attdef", &json!({ "tag": "ID", "at": [0, 1], "default": "v" })).unwrap());
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": [def.hex()], "keep": "delete" })).unwrap();
}

/// Insert block `name`, its attributes with no layer of their own.
fn following(s: &mut Session, name: &str) -> Handle {
    let h = handle(&s.execute("insert", &json!({ "name": name, "at": [0, 0] })).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs.iter_mut().for_each(|a| a.props.layer = None);
            }
        })
        .unwrap();
    h
}

fn attrib_count(s: &Session, h: Handle) -> usize {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Insert(i) => i.attribs.len(),
        _ => panic!("not a block reference"),
    }
}

#[test]
fn laydel_tells_blocks_whose_names_differ_only_in_case_apart() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "TAGS" })).unwrap();
    s.execute("layer.new", &json!({ "name": "KEEP" })).unwrap();
    block_with_id(&mut s, "Part", "KEEP");
    block_with_id(&mut s, "Other", "TAGS");
    // A file can hold two blocks that differ only in case; no command makes one.
    let d = s.doc_mut().unwrap();
    let mut other = d.blocks.remove("Other").unwrap();
    std::sync::Arc::make_mut(&mut other).name = "part".into();
    d.blocks.insert("part".into(), other);
    block_with_id(&mut s, "Solo", "TAGS");
    let kept = following(&mut s, "Part");
    let gone = following(&mut s, "part");
    // One that spells its block's name as no block does still finds it.
    let respelled = following(&mut s, "Solo");
    s.doc_mut()
        .unwrap()
        .modify_entity(respelled, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.block = "SOLO".into();
            }
        })
        .unwrap();
    let r = s.execute("laydel", &json!({ "names": ["TAGS"] })).unwrap();
    assert_eq!(r["erasedAttributes"].as_u64(), Some(2), "{r}");
    assert_eq!((attrib_count(&s, kept), attrib_count(&s, gone), attrib_count(&s, respelled)), (1, 0, 0));
}

#[test]
fn laydel_in_the_block_editor_counts_only_what_the_save_keeps() {
    // In a block's editor and in the drawing's own.
    for editor in ["Assy", "<Current Drawing>"] {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "TAGS" })).unwrap();
        block_with_id(&mut s, "Part", "TAGS");
        let nested = following(&mut s, "Part");
        s.execute("block", &json!({ "name": "Assy", "base": [0, 0], "handles": [nested.hex()], "keep": "delete" })).unwrap();
        let in_model = following(&mut s, "Part");
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let in_layout = following(&mut s, "Part");
        s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
        s.execute("bedit", &json!({ "name": editor })).unwrap();
        let r = s.execute("laydel", &json!({ "names": ["TAGS"] })).unwrap();
        // One each in model space, Layout1 and "Assy", whose editor holds that one twice.
        assert_eq!(r["erasedAttributes"].as_u64(), Some(3), "{editor}: {r}");
        s.execute("bclose", &json!({})).unwrap();
        assert_eq!((attrib_count(&s, in_model), attrib_count(&s, in_layout)), (0, 0), "{editor}");
        let saved = &s.doc().unwrap().blocks["Assy"].entities;
        assert!(!saved.is_empty(), "{editor}: the saved Assy lost its reference");
        assert!(saved.iter().all(|e| matches!(&e.kind, EntityKind::Insert(i) if i.attribs.is_empty())), "{editor}");
    }
}

#[test]
fn laydel_in_the_block_editor_goes_by_layer_names_as_the_editor_has_them() {
    // "Part" has ID on TAGS; in its editor TAGS is renamed LABELS. Either LABELS is deleted, or a
    // new layer TAGS is made, ID moved there, and that one deleted: the definition BSAVEAS keeps
    // still has ID on LABELS, which stays.
    for replaced in [false, true] {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "TAGS" })).unwrap();
        block_with_id(&mut s, "Part", "TAGS");
        let nested = following(&mut s, "Part");
        s.execute("block", &json!({ "name": "Assy", "base": [0, 0], "handles": [nested.hex()], "keep": "delete" })).unwrap();
        s.execute("bedit", &json!({ "name": "Part" })).unwrap();
        s.execute("rename", &json!({ "table": "layer", "from": "TAGS", "to": "LABELS" })).unwrap();
        let (doomed, erased, save, params) = if replaced {
            s.execute("layer.new", &json!({ "name": "TAGS" })).unwrap();
            move_def(&mut s, "ID", "TAGS");
            ("TAGS", 0, "bsaveas", json!({ "name": "Copy" }))
        } else {
            ("LABELS", 1, "bsave", json!({}))
        };
        let r = s.execute("laydel", &json!({ "names": [doomed] })).unwrap();
        assert_eq!(r["erasedAttributes"].as_u64(), Some(erased), "replaced: {replaced}, {r}");
        s.execute(save, &params).unwrap();
        s.execute("bclose", &json!({})).unwrap();
        assert!(!s.doc().unwrap().blocks["Assy"].entities.is_empty(), "replaced: {replaced}");
        // As inserted: the definition's default, with no layer of its own.
        let kept = if replaced { vec![("ID".to_string(), "v".to_string(), None)] } else { Vec::new() };
        assert_eq!(nested_values(&s), kept, "replaced: {replaced}");
    }
}
