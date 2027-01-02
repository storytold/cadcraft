//! LAYMRG merges layers into another one and LAYDEL deletes a layer with its objects: model space,
//! layouts and block definitions, typed (with confirmation) and as JSON (#286).

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use serde_json::json;

fn line_on(s: &mut Session, layer: &str, y: f64) -> String {
    s.execute("layer.current", &json!({ "name": layer })).unwrap();
    s.execute("line", &json!({ "points": [[0, y], [10, y]] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

/// Layers A and B with a line each in model space, a block "Part" holding an A line, a paper-space
/// A line and a layout viewport that freezes A and colours B.
fn drawing() -> Session {
    let mut s = Session::new();
    for n in ["A", "B", "C"] {
        s.execute("layer.new", &json!({ "name": n })).unwrap();
    }
    let a = line_on(&mut s, "A", 0.0);
    s.execute("block", &json!({ "name": "Part", "base": [0, 0], "handles": [a], "keep": "delete" })).unwrap();
    line_on(&mut s, "A", 1.0);
    line_on(&mut s, "B", 2.0);
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.execute("insert", &json!({ "name": "Part", "at": [5, 5] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    line_on(&mut s, "A", 3.0);
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    let vp = s.execute("mview", &json!({ "layout": "Layout1" })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    s.execute("viewport.set", &json!({ "handle": vp, "freeze": ["A", "C"], "colors": { "B": 1 } })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s
}

/// Objects per layer name over model space, layouts and block definitions.
fn count(s: &Session, layer: &str) -> usize {
    let d = s.doc().unwrap();
    let paper = d.layouts.iter().flat_map(|l| l.entities.iter());
    let blocks = d.blocks.values().flat_map(|b| b.entities.iter());
    d.model.iter().chain(paper).chain(blocks).filter(|e| e.common.layer.eq_ignore_ascii_case(layer)).count()
}

fn viewport_lists(s: &Session) -> Vec<(Vec<String>, Vec<String>)> {
    let d = s.doc().unwrap();
    d.layouts
        .iter()
        .flat_map(|l| l.entities.iter())
        .filter_map(|e| match &e.kind {
            EntityKind::Viewport(v) => Some((v.frozen_layers.clone(), v.layer_colors.iter().map(|(n, _)| n.clone()).collect())),
            _ => None,
        })
        .collect()
}

#[test]
fn laymrg_typed_moves_everything_and_deletes_the_source() {
    let mut s = drawing();
    assert_eq!(count(&s, "A"), 3);
    let undo = s.state().unwrap().undo.len();
    // A is current: merging it away makes the target current.
    s.execute("layer.current", &json!({ "name": "A" })).unwrap();
    let undo_cur = s.state().unwrap().undo.len();
    assert_eq!(undo_cur, undo + 1);
    s.script("LAYMRG\nN\nA\n\nN\nB\n").unwrap();
    assert!(s.prompt_text().ends_with(" [Yes/No] <No>:"), "{}", s.prompt_text());
    assert_eq!(s.log.last().map(String::as_str), Some("Do you wish to continue?"));
    assert!(s.log.iter().any(|l| l.contains("merge layer \"A\" into layer \"B\"")), "{:?}", s.log);
    s.script("Y\n").unwrap();
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().layer("A").is_none());
    assert_eq!(count(&s, "A"), 0);
    assert_eq!(count(&s, "B"), 4, "model, paper space and the block definition");
    assert_eq!(s.doc().unwrap().header.str("CLAYER", "0"), "B");
    // The viewport forgets A's freeze; B keeps its colour override.
    assert_eq!(viewport_lists(&s), vec![(vec!["C".to_string()], vec!["B".to_string()])]);
    assert_eq!(s.state().unwrap().undo.len(), undo_cur + 1, "one undo step");
    s.undo().unwrap();
    assert_eq!(count(&s, "A"), 3);

    // Answering No (or Enter) changes nothing; picking an object on the layer works too.
    let h = s.doc().unwrap().model.iter().find(|e| e.common.layer == "C" || e.common.layer == "A").map(|e| e.handle).unwrap();
    s.start("laymrg").unwrap();
    assert!(s.prompt_text().contains("Select object on layer to merge or [Name]:"), "{}", s.prompt_text());
    s.input(cadcraft_engine::Input::Pick(vec![h])).unwrap();
    assert!(s.prompt_text().contains("[Name/Undo]"), "{}", s.prompt_text());
    s.script("\nN\nC\n\n").unwrap();
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().layer("A").is_some());
}

#[test]
fn laymrg_refusals() {
    let mut s = drawing();
    for (p, why) in [
        (json!({ "from": ["A"], "to": "A" }), "itself"),
        (json!({ "from": ["0"], "to": "A" }), "layer 0"),
        (json!({ "from": ["Defpoints"], "to": "A" }), "Defpoints"),
        (json!({ "from": ["Nope"], "to": "A" }), "no layer"),
        (json!({ "from": ["A"], "to": "Nope" }), "no layer"),
        (json!({ "from": [], "to": "A" }), "required"),
    ] {
        s.execute("layer.new", &json!({ "name": "Defpoints" })).ok();
        let e = s.execute("laymrg", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(count(&s, "A"), 3);
    // Typed: the target can't be a source, layer 0 can't be picked as a source.
    s.script("LAYMRG\nN\n0\nN\nA\n\nN\nA\n").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Cannot merge layer \"0\"")), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.contains("into itself")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Select object on target layer"), "{}", s.prompt_text());
    s.cancel();
    // JSON merges several layers at once.
    let r = s.execute("laymrg", &json!({ "from": ["A", "C"], "to": "0" })).unwrap();
    assert_eq!(r["moved"], 3);
    assert!(s.doc().unwrap().layer("C").is_none());
}

#[test]
fn laymrg_respects_exact_layer_names_and_rejects_oversized_lists() {
    let mut s = Session::new();
    for name in ["Source", " Source ", "Target", " Target "] {
        s.doc_mut().unwrap().layers.push(cadcraft_engine::doc::Layer::new(name));
    }
    line_on(&mut s, " Source ", 0.0);
    line_on(&mut s, "Source", 1.0);
    let r = s.execute("laymrg", &json!({"from":[" Source "],"to":" Target "})).unwrap();
    assert_eq!(r["into"], " Target ");
    assert!(s.doc().unwrap().layer(" Source ").is_none());
    assert_eq!(count(&s, "Source"), 1);
    assert_eq!(count(&s, " Target "), 1);
    assert_eq!(count(&s, "Target"), 0);
    let before = s.doc().unwrap().clone();
    assert!(s.execute("laymrg", &json!({"from":vec!["Source"; 10_001],"to":"Target"})).is_err());
    assert_eq!(s.doc().unwrap(), &before);
}

#[test]
fn laymrg_refuses_to_transfer_layers_during_refedit() {
    let mut s = drawing();
    let reference = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle.hex();
    s.execute("refedit", &json!({"handle":reference})).unwrap();
    let before = s.doc().unwrap().clone();
    let err = s.execute("laymrg", &json!({"from":["A"],"to":"B"})).unwrap_err();
    assert!(err.to_string().contains("REFEDIT"), "{err}");
    assert_eq!(s.doc().unwrap(), &before);
    s.execute("refclose", &json!({"option":"discard"})).unwrap();
    assert!(s.doc().unwrap().layer("A").is_some());
    assert!(s.execute("laymrg", &json!({"from":["A"],"to":"B"})).is_ok());
}

#[test]
fn laydel_deletes_the_layer_and_its_objects() {
    let mut s = drawing();
    let undo = s.state().unwrap().undo.len();
    s.script("LAYDEL\nN\nA\n\n").unwrap();
    assert!(s.prompt_text().ends_with(" [Yes/No] <No>:"), "{}", s.prompt_text());
    assert_eq!(s.log.last().map(String::as_str), Some("Do you wish to continue?"));
    s.script("Y\n").unwrap();
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().layer("A").is_none());
    assert_eq!(count(&s, "A"), 0);
    assert_eq!(count(&s, "B"), 1);
    assert!(s.doc().unwrap().block("Part").is_some_and(|b| b.entities.is_empty()), "emptied, not removed");
    assert_eq!(viewport_lists(&s), vec![(vec!["C".to_string()], vec!["B".to_string()])]);
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "one undo step");

    // Refused: layer 0, Defpoints, the current layer, xref-dependent layers.
    s.execute("layer.current", &json!({ "name": "B" })).unwrap();
    let d = std::sync::Arc::make_mut(&mut s.state_mut().unwrap().doc);
    d.layers.push(cadcraft_engine::doc::Layer::new("Site|Walls"));
    d.layers.push(cadcraft_engine::doc::Layer::new("Defpoints"));
    for n in ["0", "Defpoints", "B", "Site|Walls"] {
        assert!(s.execute("laydel", &json!({ "names": [n] })).is_err(), "{n}");
        assert!(s.doc().unwrap().layer(n).is_some(), "{n}");
    }
    s.script("LAYDEL\nN\nB\n").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Cannot delete the current layer")), "{:?}", s.log);
    s.cancel();
    let r = s.execute("laydel", &json!({ "names": ["C"] })).unwrap();
    assert_eq!(r["erased"], 0);
    assert!(viewport_lists(&s).iter().all(|(f, _)| f.is_empty()));
}

#[test]
fn layer_delete_clears_viewport_overrides_for_the_layer() {
    let mut s = drawing();
    s.execute("layer.delete", &json!({ "name": "C" })).unwrap();
    assert!(s.doc().unwrap().layer("C").is_none());
    assert_eq!(viewport_lists(&s), vec![(vec!["A".to_string()], vec!["B".to_string()])]);
    s.execute("layer.delete", &json!({ "name": "b" })).unwrap_err();
    s.execute("layer.new", &json!({ "name": "C" })).unwrap();
    assert!(viewport_lists(&s).iter().all(|(f, _)| !f.contains(&"C".to_string())));
}

#[test]
fn renaming_a_layer_repoints_viewport_lists() {
    let mut s = drawing();
    assert_eq!(viewport_lists(&s), vec![(vec!["A".to_string(), "C".to_string()], vec!["B".to_string()])]);
    s.execute("rename", &json!({ "table": "layer", "from": "A", "to": "Murs" })).unwrap();
    assert_eq!(viewport_lists(&s), vec![(vec!["Murs".to_string(), "C".to_string()], vec!["B".to_string()])]);
    // layer.set's newName form (what the Properties palette sends) goes through the same path.
    s.execute("layer.set", &json!({ "name": "B", "newName": "Cloisons" })).unwrap();
    assert_eq!(viewport_lists(&s), vec![(vec!["Murs".to_string(), "C".to_string()], vec!["Cloisons".to_string()])]);
    s.undo().unwrap();
    assert_eq!(viewport_lists(&s), vec![(vec!["Murs".to_string(), "C".to_string()], vec!["B".to_string()])], "undo brings the old name back");
}

#[test]
fn grouped_layer_edits_reject_invalid_types_atomically() {
    let mut s = drawing();
    for properties in [json!({"locked": true, "frozen": "true"}), json!({"locked": true, "linetype": 5})] {
        let undo = s.state().unwrap().undo.len();
        assert!(s.execute("layer.setmany", &json!({"names": ["A", "B"], "properties": properties})).is_err());
        assert!(!s.doc().unwrap().layer("A").unwrap().locked);
        assert!(!s.doc().unwrap().layer("B").unwrap().locked);
        assert_eq!(s.state().unwrap().undo.len(), undo);
    }
    s.execute("layer.setmany", &json!({"names": ["A", "B"], "properties": {"locked": true}})).unwrap();
    assert!(s.doc().unwrap().layer("A").unwrap().locked);
    assert!(s.doc().unwrap().layer("B").unwrap().locked);
}

#[test]
fn laymrg_transfers_mleader_attribute_layers() {
    let mut s = drawing();
    s.execute("mleader", &json!({"points": [[0, 0], [10, 5]], "block": "Part"})).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    let mut attrib: cadcraft_engine::doc::Attrib = serde_json::from_value(json!({
        "tag": "A", "text": {"insert": cadcraft_engine::geom::Vec3::ZERO, "height": 1.0, "value": "1"}
    }))
    .unwrap();
    attrib.props.layer = Some("A".into());
    assert!(s.doc_mut().unwrap().model.modify(h, |e| {
        let EntityKind::MLeader(m) = &mut e.kind else { panic!("expected multileader") };
        m.block.as_mut().unwrap().attribs.push(attrib);
    }));
    s.execute("laymrg", &json!({"from": ["A"], "to": "B"})).unwrap();
    assert!(s.doc().unwrap().layer("A").is_none());
    let e = s.doc().unwrap().model.iter().find(|e| e.handle == h).unwrap();
    let EntityKind::MLeader(m) = &e.kind else { panic!("expected multileader") };
    assert_eq!(m.block.as_ref().unwrap().attribs.last().unwrap().props.layer.as_deref(), Some("B"));
}

#[test]
fn grouped_edits_allow_unrelated_changes_to_a_frozen_current_layer() {
    let mut s = drawing();
    s.execute("layer.current", &json!({"name": "A"})).unwrap();
    s.doc_mut().unwrap().layer_mut("A").unwrap().frozen = true;
    s.execute("layer.setmany", &json!({"names": ["A", "B"], "properties": {"locked": true}})).unwrap();
    assert!(s.doc().unwrap().layer("A").unwrap().locked);
    assert!(s.doc().unwrap().layer("B").unwrap().locked);
    assert!(s.doc().unwrap().layer("A").unwrap().frozen);
    assert!(s.execute("layer.setmany", &json!({"names": ["B", "A"], "properties": {"frozen": true}})).is_err());
    assert!(!s.doc().unwrap().layer("B").unwrap().frozen);
}

/// The Block Editor keeps the drawing's other objects with it, so LAYMRG, LAYDEL and a delete made
/// there reach them too: BCLOSE saving leaves nothing on a removed layer and is one undo step, and
/// discarding leaves the drawing as it was.
#[test]
fn layer_merge_and_delete_in_the_block_editor_reach_the_rest_of_the_drawing() {
    // Layer A has two lines outside the block Part and one inside it, B has one outside.
    for (command, params, after) in
        [("laymrg", json!({"from":["A"],"to":"B"}), (0, 4)), ("laydel", json!({"names":["A"]}), (0, 1)), ("laydel", json!({"names":["B"]}), (3, 0))]
    {
        for save in [true, false] {
            let mut s = drawing();
            let before = s.doc().unwrap().clone();
            s.execute("bedit", &json!({"name":"Part"})).unwrap();
            // B has no object in the edited block, but it has one outside.
            let err = s.execute("layer.delete", &json!({"name":"B"})).unwrap_err();
            assert!(err.to_string().contains("has objects"), "{err}");
            s.execute("layer.delete", &json!({"name":"C"})).unwrap();
            s.execute(command, &params).unwrap();
            s.execute("bclose", &json!({ "save": save })).unwrap();
            if save {
                assert!(s.doc().unwrap().layer("C").is_none(), "{command}");
                assert_eq!((count(&s, "A"), count(&s, "B")), after, "{command} {params}");
                s.undo().unwrap();
            }
            assert_eq!(s.doc().unwrap().layers, before.layers, "{command} save {save}");
            assert_eq!((count(&s, "A"), count(&s, "B")), (3, 1), "{command} save {save}");
        }
    }
}

#[test]
fn grouped_plot_enable_skips_only_defpoints() {
    let mut s = drawing();
    assert!(s.doc().unwrap().layer("Defpoints").is_some());
    s.execute("layer.set", &json!({"name":"A","plot":false})).unwrap();
    let before = s.state().unwrap().undo.len();
    let output = s.execute("layer.setmany", &json!({"names":["Defpoints","A"],"properties":{"plot":true,"locked":true}})).unwrap();
    assert!(output["message"].as_str().unwrap().contains("Defpoints"));
    assert!(s.doc().unwrap().layer("A").unwrap().plot);
    assert!(!s.doc().unwrap().layer("Defpoints").unwrap().plot);
    assert!(s.doc().unwrap().layer("Defpoints").unwrap().locked);
    assert_eq!(s.state().unwrap().undo.len(), before + 1);
    s.undo().unwrap();
    assert!(!s.doc().unwrap().layer("A").unwrap().plot);
    assert!(!s.doc().unwrap().layer("Defpoints").unwrap().locked);
}

#[test]
fn grouped_edit_prefers_exact_layer_names_before_trimming() {
    let mut s = drawing();
    s.doc_mut().unwrap().layers.push(cadcraft_engine::doc::Layer::new(" A "));
    s.execute("layer.setmany", &json!({"names":[" A "," B "],"properties":{"locked":true}})).unwrap();
    let d = s.doc().unwrap();
    assert!(d.layer(" A ").unwrap().locked);
    assert!(!d.layer("A").unwrap().locked);
    assert!(d.layer("B").unwrap().locked);
}
