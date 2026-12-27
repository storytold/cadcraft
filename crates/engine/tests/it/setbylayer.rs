//! SETBYLAYER: the JSON form, the typed form with its options, locked layers, block definitions
//! and Undo.

use cadcraft_doc::{Common, EntityKind, Handle, Lineweight, Transparency};
use cadcraft_engine::Session;
use cadcraft_engine::doc::color::Color;
use serde_json::{Value, json};

/// Give `h` an explicit colour, linetype, lineweight, transparency and plot style.
fn override_all(s: &mut Session, h: Handle) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            e.common.color = Color::Index(1);
            e.common.linetype = "Dashed".into();
            e.common.lineweight = Lineweight::Mm100(50);
            e.common.transparency = Transparency::Percent(30);
            e.common.plot_style = "Normal".into();
        })
        .unwrap();
}

fn common(s: &Session, h: Handle) -> Common {
    s.doc().unwrap().entity(h).unwrap().common.clone()
}

fn is_by_layer(c: &Common) -> bool {
    c.color == Color::ByLayer
        && c.linetype.eq_ignore_ascii_case("ByLayer")
        && c.lineweight == Lineweight::ByLayer
        && c.transparency == Transparency::ByLayer
        && c.plot_style.eq_ignore_ascii_case("ByLayer")
}

fn line(s: &mut Session, y: i32) -> Handle {
    let r = s.execute("line", &json!({ "points": [[0, y], [10, y]] })).unwrap();
    s.set_selection(Vec::new());
    h(&r["handles"][0])
}

fn h(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn hex(hs: &[Handle]) -> Vec<String> {
    hs.iter().map(|h| h.hex()).collect()
}

#[test]
fn json_form_sets_every_property_by_layer_and_undoes_in_one_step() {
    let mut s = Session::new();
    let (a, b) = (line(&mut s, 0), line(&mut s, 5));
    override_all(&mut s, a);
    override_all(&mut s, b);
    let undo = s.state().unwrap().undo.len();
    let r = s.execute("setbylayer", &json!({ "handles": hex(&[a]) })).unwrap();
    assert_eq!(r["changed"], 1);
    assert!(is_by_layer(&common(&s, a)));
    assert!(!is_by_layer(&common(&s, b)), "only the given objects change");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    s.undo().unwrap();
    assert_eq!(common(&s, a).color, Color::Index(1));
    assert_eq!(common(&s, a).lineweight, Lineweight::Mm100(50));
}

#[test]
fn json_form_takes_the_selection_and_a_property_list() {
    let mut s = Session::new();
    let a = line(&mut s, 0);
    override_all(&mut s, a);
    s.set_selection(vec![a]);
    s.execute("setbylayer", &json!({ "properties": ["color", "lineweight"] })).unwrap();
    let c = common(&s, a);
    assert_eq!(c.color, Color::ByLayer);
    assert_eq!(c.lineweight, Lineweight::ByLayer);
    assert!(c.linetype.eq_ignore_ascii_case("Dashed"), "a property left out keeps its value");
    assert_eq!(c.transparency, Transparency::Percent(30));
    for properties in [json!([]), json!(["material"]), json!(["nosuch"]), json!("color")] {
        let before = s.state().unwrap().undo.len();
        let p = json!({ "handles": hex(&[a]), "properties": properties });
        assert!(s.execute("setbylayer", &p).is_err(), "{p}");
        assert_eq!(s.state().unwrap().undo.len(), before);
    }
    s.set_selection(Vec::new());
    assert!(s.execute("setbylayer", &json!({})).is_err(), "nothing selected");
    assert!(s.execute("setbylayer", &json!({ "handles": ["FFFF"] })).is_err(), "a handle that names nothing");
}

#[test]
fn by_block_values_change_only_when_asked() {
    let mut s = Session::new();
    let a = line(&mut s, 0);
    s.doc_mut()
        .unwrap()
        .modify_entity(a, |e| {
            e.common.color = Color::ByBlock;
            e.common.lineweight = Lineweight::Mm100(25);
        })
        .unwrap();
    s.execute("setbylayer", &json!({ "handles": hex(&[a]), "byBlock": false })).unwrap();
    assert_eq!(common(&s, a).color, Color::ByBlock, "ByBlock stays");
    assert_eq!(common(&s, a).lineweight, Lineweight::ByLayer, "an explicit value still goes");
    s.execute("setbylayer", &json!({ "handles": hex(&[a]), "byBlock": true })).unwrap();
    assert_eq!(common(&s, a).color, Color::ByLayer);
}

#[test]
fn a_locked_layer_is_left_alone() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "L" })).unwrap();
    let (a, b) = (line(&mut s, 0), line(&mut s, 5));
    override_all(&mut s, a);
    override_all(&mut s, b);
    s.doc_mut().unwrap().modify_entity(b, |e| e.common.layer = "L".into()).unwrap();
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    let r = s.execute("setbylayer", &json!({ "handles": hex(&[a, b]) })).unwrap();
    assert_eq!(r["changed"], 1);
    assert_eq!(r["locked"], json!(hex(&[b])));
    assert!(is_by_layer(&common(&s, a)));
    assert_eq!(common(&s, b).color, Color::Index(1));
}

/// A block with one overridden line and a nested block with another; one reference in the model.
fn block_scene(s: &mut Session) -> (Handle, Handle, Handle) {
    let inner = line(s, 0);
    override_all(s, inner);
    s.execute("block", &json!({ "name": "INNER", "base": [0, 0], "handles": hex(&[inner]), "keep": "delete" })).unwrap();
    let ins_inner = h(&s.execute("insert", &json!({ "name": "INNER", "at": [0, 0] })).unwrap()["handle"]);
    let outer = line(s, 3);
    override_all(s, outer);
    s.execute("block", &json!({ "name": "OUTER", "base": [0, 0], "handles": hex(&[ins_inner, outer]), "keep": "delete" })).unwrap();
    let ins = h(&s.execute("insert", &json!({ "name": "OUTER", "at": [20, 0] })).unwrap()["handle"]);
    s.execute("properties.set", &json!({ "handles": [ins.hex()], "color": 3 })).unwrap();
    s.set_selection(Vec::new());
    (ins, inner, outer)
}

fn definition_lines(s: &Session, block: &str) -> Vec<Common> {
    let b = s.doc().unwrap().block(block).unwrap();
    b.entities.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).map(|e| e.common.clone()).collect()
}

#[test]
fn include_blocks_reaches_the_definitions_of_selected_references() {
    let mut s = Session::new();
    let (ins, ..) = block_scene(&mut s);
    // Without it only the reference itself changes.
    s.execute("setbylayer", &json!({ "handles": hex(&[ins]), "includeBlocks": false })).unwrap();
    assert_eq!(common(&s, ins).color, Color::ByLayer);
    assert!(definition_lines(&s, "OUTER").iter().all(|c| c.color == Color::Index(1)));
    // With it the definition and the block nested in it change as well, and one Undo takes all back.
    let undo = s.state().unwrap().undo.len();
    let r = s.execute("setbylayer", &json!({ "handles": hex(&[ins]), "includeBlocks": true })).unwrap();
    assert_eq!(r["changedInBlocks"], 2);
    assert_eq!(r["truncated"], false, "a walk that reached every block is complete: {r}");
    assert!(definition_lines(&s, "OUTER").iter().all(is_by_layer));
    assert!(definition_lines(&s, "INNER").iter().all(is_by_layer));
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    s.undo().unwrap();
    assert!(definition_lines(&s, "OUTER").iter().all(|c| c.color == Color::Index(1)));
    assert!(definition_lines(&s, "INNER").iter().all(|c| c.color == Color::Index(1)));
}

/// Include blocks changes the one definition, so an instance that was not selected shows the change
/// too: the selected reference and the unselected one name the same block.
#[test]
fn include_blocks_changes_the_definition_an_unselected_instance_also_shows() {
    let mut s = Session::new();
    let inner = line(&mut s, 0);
    override_all(&mut s, inner);
    s.execute("block", &json!({ "name": "SHARED", "base": [0, 0], "handles": hex(&[inner]), "keep": "delete" })).unwrap();
    let selected = h(&s.execute("insert", &json!({ "name": "SHARED", "at": [20, 0] })).unwrap()["handle"]);
    let unselected = h(&s.execute("insert", &json!({ "name": "SHARED", "at": [40, 0] })).unwrap()["handle"]);
    // An override of its own, so "unchanged" below means the reference kept it, not that it was ByLayer already.
    s.doc_mut().unwrap().modify_entity(unselected, |e| e.common.color = Color::Index(2)).unwrap();
    s.set_selection(Vec::new());
    let unselected_before = common(&s, unselected);
    assert_eq!(unselected_before.color, Color::Index(2));
    assert_eq!(block_override_color(&s, "SHARED"), vec![Color::Index(1)]);

    let r = s.execute("setbylayer", &json!({ "handles": hex(&[selected]), "includeBlocks": true })).unwrap();
    assert_eq!(r["changedInBlocks"], 1, "{r}");
    assert!(definition_lines(&s, "SHARED").iter().all(is_by_layer), "the shared definition changed");
    assert_eq!(common(&s, unselected), unselected_before, "the unselected reference itself was not selected");
    assert_eq!(common(&s, unselected).color, Color::Index(2), "its own override stays");
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(unselected).unwrap().kind else { panic!("not an insert") };
    assert_eq!(i.block, "SHARED", "it still shows the changed definition");
}

#[test]
fn a_reference_on_a_locked_layer_keeps_its_block_as_it_is() {
    let mut s = Session::new();
    let (ins, ..) = block_scene(&mut s);
    s.execute("layer.new", &json!({ "name": "L" })).unwrap();
    s.doc_mut().unwrap().modify_entity(ins, |e| e.common.layer = "L".into()).unwrap();
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    s.execute("setbylayer", &json!({ "handles": hex(&[ins]) })).unwrap();
    assert!(definition_lines(&s, "OUTER").iter().all(|c| c.color == Color::Index(1)));
}

#[test]
fn typed_form_asks_for_the_two_options_and_applies_them() {
    let mut s = Session::new();
    let (ins, ..) = block_scene(&mut s);
    s.doc_mut().unwrap().modify_entity(ins, |e| e.common.lineweight = Lineweight::ByBlock).unwrap();
    let undo = s.state().unwrap().undo.len();
    s.start("setbylayer").unwrap();
    assert!(s.picking_objects(), "{}", s.prompt_text());
    s.input(cadcraft_engine::Input::Pick(vec![ins])).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.prompt_text().contains("Change ByBlock to ByLayer?"), "{}", s.prompt_text());
    s.cmdline("n").unwrap();
    assert!(s.prompt_text().contains("Include blocks?"), "{}", s.prompt_text());
    assert!(s.prompt_text().contains("every instance"), "{}", s.prompt_text());
    s.cmdline("y").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(common(&s, ins).color, Color::ByLayer);
    assert_eq!(common(&s, ins).lineweight, Lineweight::ByBlock, "No kept the ByBlock value");
    assert!(definition_lines(&s, "OUTER").iter().all(is_by_layer));
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    assert!(s.selection().is_empty());
    s.undo().unwrap();
    assert_eq!(common(&s, ins).color, Color::Index(3));
}

#[test]
fn typed_form_settings_choose_the_properties_and_enter_takes_the_defaults() {
    let mut s = Session::new();
    let a = line(&mut s, 0);
    override_all(&mut s, a);
    s.start("setbylayer").unwrap();
    s.cmdline("s").unwrap();
    s.cmdline("li").unwrap();
    s.cmdline("c").unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.picking_objects(), "back to the objects: {}", s.prompt_text());
    s.input(cadcraft_engine::Input::Pick(vec![a])).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let c = common(&s, a);
    assert_eq!(c.color, Color::Index(1), "Color was switched off");
    assert!(c.linetype.eq_ignore_ascii_case("Dashed"), "Linetype was switched off");
    assert_eq!(c.lineweight, Lineweight::ByLayer);
    assert_eq!(c.transparency, Transparency::ByLayer);
}

#[test]
fn the_own_properties_of_an_attribute_go_back_to_its_layer_too() {
    let mut s = Session::new();
    s.execute("attdef", &json!({ "tag": "T", "default": "x", "at": [0, 0], "height": 1 })).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": hs, "keep": "delete" })).unwrap();
    let ins = h(&s.execute("insert", &json!({ "name": "B", "at": [0, 0], "attribs": { "T": "v" } })).unwrap()["handle"]);
    s.doc_mut()
        .unwrap()
        .modify_entity(ins, |e| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!("not an insert") };
            i.attribs[0].props.color = Some(Color::Index(1));
            i.attribs[0].props.linetype = Some("Dashed".into());
            i.attribs[0].props.lineweight = Some(Lineweight::Mm100(50));
        })
        .unwrap();
    let attrib = |s: &Session| {
        let EntityKind::Insert(i) = &s.doc().unwrap().entity(ins).unwrap().kind else { panic!("not an insert") };
        i.attribs[0].props.clone()
    };
    s.execute("setbylayer", &json!({ "handles": [ins.hex()], "properties": ["lineweight"] })).unwrap();
    let p = attrib(&s);
    assert_eq!(p.lineweight, Some(Lineweight::ByLayer));
    assert_eq!(p.color, Some(Color::Index(1)), "only the chosen properties change");
    s.execute("setbylayer", &json!({ "handles": [ins.hex()] })).unwrap();
    let p = attrib(&s);
    assert_eq!(p.color, Some(Color::ByLayer));
    assert!(p.linetype.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("ByLayer")));
}

#[test]
fn a_reference_that_spells_the_block_name_in_another_case_still_reaches_the_definition() {
    let mut s = Session::new();
    let (ins, ..) = block_scene(&mut s);
    s.doc_mut()
        .unwrap()
        .modify_entity(ins, |e| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!("not an insert") };
            i.block = i.block.to_ascii_lowercase();
        })
        .unwrap();
    let r = s.execute("setbylayer", &json!({ "handles": hex(&[ins]) })).unwrap();
    assert!(r["changedInBlocks"].as_u64().unwrap() > 0);
    assert!(definition_lines(&s, "OUTER").iter().all(is_by_layer));
}

#[test]
fn objects_that_are_already_by_layer_leave_no_undo_step() {
    let mut s = Session::new();
    let a = line(&mut s, 0);
    let undo = s.state().unwrap().undo.len();
    let r = s.execute("setbylayer", &json!({ "handles": hex(&[a]) })).unwrap();
    assert_eq!(r["changed"], 0);
    assert_eq!(s.state().unwrap().undo.len(), undo);
}

fn block_override_color(s: &Session, block: &str) -> Vec<Color> {
    definition_lines(s, block).iter().map(|c| c.color).collect()
}

/// While a reference is edited in place, the block definitions are not the working set's: a
/// reference handle given to SETBYLAYER (the hidden original, or an unlocked reference of another
/// block inside the working set) does not reach them, and REFCLOSE Discard leaves them as they were.
#[test]
fn block_definitions_are_left_alone_during_refedit() {
    let mut s = Session::new();
    // Block C holds an overridden line; block B holds a line and a reference to C.
    let c_line = line(&mut s, 0);
    override_all(&mut s, c_line);
    s.execute("block", &json!({ "name": "C", "base": [0, 0], "handles": hex(&[c_line]), "keep": "delete" })).unwrap();
    let c_ref = h(&s.execute("insert", &json!({ "name": "C", "at": [0, 0] })).unwrap()["handle"]);
    let b_line = line(&mut s, 3);
    override_all(&mut s, b_line);
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": hex(&[b_line, c_ref]), "keep": "delete" })).unwrap();
    let a = h(&s.execute("insert", &json!({ "name": "B", "at": [20, 0] })).unwrap()["handle"]);
    s.set_selection(Vec::new());
    let (b_before, c_before) = (block_override_color(&s, "B"), block_override_color(&s, "C"));

    let work: Vec<Handle> = s.execute("refedit", &json!({ "handle": a.hex() })).unwrap()["working"].as_array().unwrap().iter().map(h).collect();
    let working_ref = *work
        .iter()
        .find(|w| matches!(s.doc().unwrap().entity(**w).unwrap().kind, EntityKind::Insert(_)))
        .expect("the reference to C is in the working set");
    // The hidden original and the working reference both name a definition; neither is written.
    for given in [a, working_ref] {
        let r = s.execute("setbylayer", &json!({ "handles": hex(&[given]) })).unwrap();
        assert_eq!(r["changedInBlocks"], 0, "{r}");
    }
    assert_eq!(block_override_color(&s, "B"), b_before);
    assert_eq!(block_override_color(&s, "C"), c_before);
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert_eq!(block_override_color(&s, "B"), b_before, "Discard leaves the block as it was");
    assert_eq!(block_override_color(&s, "C"), c_before, "and the nested one too");
}

/// A run whose objects were picked inside a REFEDIT must not write a block definition once that edit
/// has ended: REFCLOSE Discard can run from the JSON form while the typed run waits at Include
/// blocks, and then the run has no working set behind it.
#[test]
fn a_typed_run_picked_inside_refedit_does_not_outlive_that_edit() {
    let mut s = Session::new();
    let inner = line(&mut s, 0);
    override_all(&mut s, inner);
    s.execute("block", &json!({ "name": "SHARED", "base": [0, 0], "handles": hex(&[inner]), "keep": "delete" })).unwrap();
    let c_line = line(&mut s, 3);
    s.execute("block", &json!({ "name": "C", "base": [0, 0], "handles": hex(&[c_line]), "keep": "delete" })).unwrap();
    let c_ref = h(&s.execute("insert", &json!({ "name": "C", "at": [40, 0] })).unwrap()["handle"]);
    // A host reference to SHARED, brought into the working set by REFSET Add: Discard keeps it.
    let host = h(&s.execute("insert", &json!({ "name": "SHARED", "at": [20, 0] })).unwrap()["handle"]);
    s.set_selection(Vec::new());
    s.execute("refedit", &json!({ "handle": c_ref.hex() })).unwrap();
    s.execute("refset", &json!({ "add": [host.hex()] })).unwrap();

    s.set_selection(vec![host]);
    s.start("setbylayer").unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.prompt_text().contains("Include blocks?"), "{}", s.prompt_text());
    assert!(s.prompt_text().contains("every instance"), "{}", s.prompt_text());
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert!(s.doc().unwrap().refedit.is_none());

    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(block_override_color(&s, "SHARED"), vec![Color::Index(1)], "the shared definition was not changed");
}

/// Closing a REFEDIT and opening another on the same reference is a new working set: a run picked
/// under the first must not write once the second is open and waiting at Include blocks, even
/// when the host object is back in the working set.
#[test]
fn a_typed_run_does_not_bind_to_a_reopened_refedit_on_the_same_reference() {
    let mut s = Session::new();
    let inner = line(&mut s, 0);
    override_all(&mut s, inner);
    s.execute("block", &json!({ "name": "SHARED", "base": [0, 0], "handles": hex(&[inner]), "keep": "delete" })).unwrap();
    let c_line = line(&mut s, 3);
    s.execute("block", &json!({ "name": "C", "base": [0, 0], "handles": hex(&[c_line]), "keep": "delete" })).unwrap();
    let c_ref = h(&s.execute("insert", &json!({ "name": "C", "at": [40, 0] })).unwrap()["handle"]);
    let host = h(&s.execute("insert", &json!({ "name": "SHARED", "at": [20, 0] })).unwrap()["handle"]);
    s.set_selection(Vec::new());
    s.execute("refedit", &json!({ "handle": c_ref.hex() })).unwrap();
    s.execute("refset", &json!({ "add": [host.hex()] })).unwrap();

    s.set_selection(vec![host]);
    s.start("setbylayer").unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.prompt_text().contains("Include blocks?"), "{}", s.prompt_text());
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();

    // The same reference, a new edit, the host brought back into its working set.
    s.execute("refedit", &json!({ "handle": c_ref.hex() })).unwrap();
    s.execute("refset", &json!({ "add": [host.hex()] })).unwrap();
    assert!(s.doc().unwrap().refedit.is_some());

    s.log.clear();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.log.iter().any(|l| l.contains("A REFEDIT started or ended")), "{:?}", s.log);
    assert_eq!(block_override_color(&s, "SHARED"), vec![Color::Index(1)], "the shared definition was not changed");
}

/// An object outside the working set is left alone and counted, as -ATTEDIT does, instead of being
/// changed and then undone by the working-set guard after the count was printed.
#[test]
fn objects_outside_the_refedit_working_set_are_counted_not_changed() {
    let mut s = Session::new();
    let (ins, ..) = block_scene(&mut s);
    let outside = line(&mut s, 40);
    override_all(&mut s, outside);
    s.execute("refedit", &json!({ "handle": ins.hex() })).unwrap();
    let r = s.execute("setbylayer", &json!({ "handles": hex(&[outside]) })).unwrap();
    assert_eq!(r["changed"], 0, "{r}");
    assert_eq!(r["outside"], json!(hex(&[outside])), "{r}");
    assert_eq!(common(&s, outside).color, Color::Index(1));

    s.log.clear();
    // The picking prompt takes working-set objects only, so the object comes as the selection made first.
    s.set_selection(vec![outside]);
    s.start("setbylayer").unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.log.iter().any(|l| l.contains("not in the working set")), "{:?}", s.log);
    assert!(!s.log.iter().any(|l| l.contains("Only the working set")), "{:?}", s.log);
    assert!(!s.log.iter().any(|l| l.contains("1 object(s) set to ByLayer")), "no count for what did not change: {:?}", s.log);
    assert_eq!(common(&s, outside).color, Color::Index(1));
}

/// Two definitions whose names differ only in case are two definitions: each reference reaches its
/// own, not the first one named.
#[test]
fn definitions_that_differ_only_in_case_are_each_reached() {
    let mut s = Session::new();
    let first = line(&mut s, 0);
    override_all(&mut s, first);
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": hex(&[first]), "keep": "delete" })).unwrap();
    let second = line(&mut s, 5);
    override_all(&mut s, second);
    s.execute("block", &json!({ "name": "TMP", "base": [0, 0], "handles": hex(&[second]), "keep": "delete" })).unwrap();
    {
        let d = s.doc_mut().unwrap();
        let mut lower = (**d.blocks.get("TMP").unwrap()).clone();
        lower.name = "b".into();
        d.blocks.remove("TMP");
        d.blocks.insert("b".into(), std::sync::Arc::new(lower));
    }
    let upper_ref = h(&s.execute("insert", &json!({ "name": "B", "at": [20, 0] })).unwrap()["handle"]);
    let lower_ref = h(&s.execute("insert", &json!({ "name": "B", "at": [30, 0] })).unwrap()["handle"]);
    s.doc_mut()
        .unwrap()
        .modify_entity(lower_ref, |e| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!("not an insert") };
            i.block = "b".into();
        })
        .unwrap();
    s.set_selection(Vec::new());
    assert!(s.doc().unwrap().blocks.contains_key("B") && s.doc().unwrap().blocks.contains_key("b"));
    let r = s.execute("setbylayer", &json!({ "handles": hex(&[upper_ref, lower_ref]) })).unwrap();
    assert_eq!(r["changedInBlocks"], 2, "{r}");
    assert!(definition_lines(&s, "B").iter().all(is_by_layer));
    assert!(definition_lines(&s, "b").iter().all(is_by_layer));
}

/// A generated model for the walk's block limit (100,000): block `TOP` holds references to `count`
/// copies of a block with one red line, and the model holds one reference to `TOP`.
/// Returns the reference to `TOP` and the copies' names.
fn wide_scene(s: &mut Session, count: usize) -> (Handle, Vec<String>) {
    let leaf_line = line(s, 0);
    override_all(s, leaf_line);
    s.execute("block", &json!({ "name": "LEAF", "base": [0, 0], "handles": hex(&[leaf_line]), "keep": "delete" })).unwrap();
    let leaf_ref = h(&s.execute("insert", &json!({ "name": "LEAF", "at": [0, 0] })).unwrap()["handle"]);
    s.execute("block", &json!({ "name": "TOP", "base": [0, 0], "handles": hex(&[leaf_ref]), "keep": "delete" })).unwrap();
    let top = h(&s.execute("insert", &json!({ "name": "TOP", "at": [0, 0] })).unwrap()["handle"]);
    s.set_selection(Vec::new());
    let names: Vec<String> = (0..count).map(|i| format!("L{i:06}")).collect();
    let d = s.doc_mut().unwrap();
    let leaf = d.blocks.get("LEAF").unwrap().clone();
    let mut top_def = (**d.blocks.get("TOP").unwrap()).clone();
    let template = (**top_def.entities.iter().next().unwrap()).clone();
    for name in &names {
        let mut b = (*leaf).clone();
        b.name = name.clone();
        d.blocks.insert(name.clone(), std::sync::Arc::new(b));
        let mut r = template.clone();
        r.handle = d.new_handle();
        let EntityKind::Insert(i) = &mut r.kind else { panic!("not an insert") };
        i.block = name.clone();
        top_def.entities.push(r);
    }
    d.blocks.insert("TOP".into(), std::sync::Arc::new(top_def));
    (top, names)
}

/// A walk that stops at the block limit leaves the definitions past it unchanged. The result says
/// so (`truncated` and the message) instead of reading as a full success, and the REFEDIT count
/// stays apart from it.
#[test]
fn a_walk_stopped_by_the_block_limit_is_reported_as_partial() {
    let mut s = Session::new();
    // `TOP` and the copies are more definitions than the walk takes.
    let (top, names) = wide_scene(&mut s, 100_001);

    let r = s.execute("setbylayer", &json!({ "handles": hex(&[top]) })).unwrap();
    assert_eq!(r["truncated"], true, "{r}");
    assert_eq!(r["blocksLeft"], 0, "no REFEDIT skip: {r}");
    assert!(r["message"].as_str().unwrap().contains("partly"), "{r}");
    assert!(definition_lines(&s, &names[0]).iter().all(is_by_layer), "the blocks walked are changed");
    let last = names.last().unwrap();
    assert!(definition_lines(&s, last).iter().all(|c| c.color == Color::Index(1)), "the blocks past the limit are not");
}

/// The limit is reached with only an xref definition still queued: the walk never changes an xref's
/// objects, so nothing is left undone and the run is not partial.
#[test]
fn a_queue_of_only_xref_definitions_at_the_block_limit_is_not_partial() {
    let mut s = Session::new();
    // `TOP`, `LEAF` (the reference `TOP` starts with) and the first 99,998 copies fill the walk; the
    // last copy is the only one queued past it, and it is an xref.
    let (top, names) = wide_scene(&mut s, 99_999);
    let last = names.last().unwrap().clone();
    {
        let d = s.doc_mut().unwrap();
        let mut b = (**d.blocks.get(&last).unwrap()).clone();
        b.xref_path = Some("other.dwg".into());
        d.blocks.insert(last, std::sync::Arc::new(b));
    }

    let r = s.execute("setbylayer", &json!({ "handles": hex(&[top]) })).unwrap();
    assert_eq!(r["truncated"], false, "only an xref is left in the queue: {r}");
    assert!(!r["message"].as_str().unwrap().contains("partly"), "{r}");
    assert!(definition_lines(&s, &names[0]).iter().all(is_by_layer), "the blocks walked are changed");
}

/// A JSON REFSET Add that the session acknowledged while the typed command waits for its options
/// stays in force when the command then resets that object: the working-set guard at the end of the
/// typed command must not take the Add back with the reset.
#[test]
fn a_refset_add_made_while_the_typed_command_waits_survives_its_reset() {
    let mut s = Session::new();
    let (ins, ..) = block_scene(&mut s);
    let host = line(&mut s, 40);
    override_all(&mut s, host);
    s.execute("refedit", &json!({ "handle": ins.hex() })).unwrap();
    assert!(!s.execute("refset", &json!({})).unwrap()["working"].as_array().unwrap().contains(&json!(host.hex())));

    // The host line is outside the working set, so SETBYLAYER takes it as the selection made first
    // and asks for its options.
    s.set_selection(vec![host]);
    s.start("setbylayer").unwrap();
    assert!(s.prompt_text().contains("Change ByBlock to ByLayer?"), "{}", s.prompt_text());
    let r = s.execute("refset", &json!({ "add": [host.hex()] })).unwrap();
    assert_eq!(r["added"], 1, "{r}");

    s.log.clear();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!s.log.iter().any(|l| l.contains("Only the working set")), "the Add was acknowledged: {:?}", s.log);
    assert!(is_by_layer(&common(&s, host)), "the object is reset: {:?}", s.log);
    let working = s.execute("refset", &json!({})).unwrap();
    assert!(working["working"].as_array().unwrap().contains(&json!(host.hex())), "the Add is still in force: {working}");
}
