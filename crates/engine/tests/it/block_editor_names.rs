//! RENAME, PURGE and LAYDEL in the Block Editor work on the tables of the drawing, so they also
//! have to reach the drawing's own objects, which the editor does not show: BSAVE and BCLOSE put
//! these back beside the changed tables.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, EntityStore};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn rename(s: &mut Session, table: &str, from: &str, to: &str) {
    run(s, "rename", json!({ "table": table, "from": from, "to": to }));
}

fn line(s: &mut Session, length: f64, layer: &str) -> Value {
    let line = run(s, "line", json!({ "points": [[0, 0], [length, 0]] }))["handles"].clone();
    run(s, "properties.set", json!({ "handles": line, "layer": layer }));
    line
}

/// The Block Editor open on block DOOR of a drawing that has it, block WINDOW and a line in model
/// space and on a sheet, each on a layer of its own colour.
fn editing_door() -> Session {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::new();
    for (name, color) in [("WOOD", 1), ("GLASS", 2), ("WALLS", 3)] {
        run(&mut s, "layer.new", json!({ "name": name, "color": color }));
    }
    for (name, length, layer) in [("DOOR", 9.0, "WOOD"), ("WINDOW", 7.0, "GLASS")] {
        let line = line(&mut s, length, layer);
        run(&mut s, "block", json!({ "name": name, "base": [0, 0], "handles": line, "keep": "delete" }));
    }
    for space in ["Model", "Layout1"] {
        run(&mut s, "layout.set", json!({ "name": space }));
        line(&mut s, 5.0, "WALLS");
        for name in ["DOOR", "WINDOW"] {
            run(&mut s, "insert", json!({ "name": name, "at": [0, 9] }));
        }
    }
    run(&mut s, "layout.set", json!({ "name": "Model" }));
    run(&mut s, "bedit", json!({ "name": "DOOR" }));
    s
}

/// The length and the colour of each line that `store` draws, those of its blocks included.
fn lines(d: &Drawing, store: &EntityStore) -> Vec<(f64, String)> {
    let drawn = store.iter().flat_map(|e| match &e.kind {
        EntityKind::Line(l) => vec![((l.b - l.a).len(), format!("{:?}", d.layer(&e.common.layer).map(|l| l.color)))],
        EntityKind::Insert(i) => d.block(&i.block).map(|b| lines(d, &b.entities)).unwrap_or_default(),
        _ => Vec::new(),
    });
    drawn.collect()
}

/// What model space and the sheet draw.
fn picture(d: &Drawing) -> [Vec<(f64, String)>; 2] {
    [&d.model, &d.layouts[0].entities].map(|store| lines(d, store))
}

/// The drawing in the session, and as a DXF and a DWG give it back.
fn saved(s: &Session) -> Vec<(&'static str, Drawing)> {
    let d = s.doc().unwrap();
    let files = ["plan.dxf", "plan.dwg"].map(|name| (name, cadcraft_io::read(&cadcraft_io::write(d, name).unwrap(), name).unwrap()));
    std::iter::once(("the session", d.clone())).chain(files).collect()
}

/// The names of the drawing's blocks and of the layers its objects can be on.
fn names(d: &Drawing) -> Vec<&str> {
    let blocks = d.blocks.values().map(|b| b.name.as_str()).filter(|n| !n.starts_with("*Paper") && !n.starts_with("*Model"));
    let mut names: Vec<&str> = blocks.chain(d.layers.iter().map(|l| l.name.as_str())).filter(|n| *n != "0" && *n != "Defpoints").collect();
    names.sort_unstable();
    names
}

const NAMES: [&str; 5] = ["DOOR", "GLASS", "WALLS", "WINDOW", "WOOD"];

#[test]
fn a_rename_in_the_editor_reaches_the_drawing() {
    for (table, from, to) in [("block", "DOOR", "PORTAL"), ("block", "WINDOW", "PANE"), ("layer", "WALLS", "BRICK"), ("layer", "WOOD", "OAK")] {
        for bsave in [false, true] {
            let mut s = editing_door();
            let before = picture(s.state().unwrap().drawing());
            rename(&mut s, table, from, to);
            let edited = if from == "DOOR" { to } else { "DOOR" };
            assert_eq!(s.state().unwrap().block_editor(), Some(edited));
            for id in ["layout.new", "vpclip"] {
                let refused = s.execute(id, &json!({})).unwrap_err().to_string();
                assert!(refused.contains(&format!("\"{edited}\"")), "{id}: {refused}");
            }
            if bsave {
                run(&mut s, "bsave", json!({}));
            }
            assert_eq!(picture(&s.state().unwrap().recovery_drawing().unwrap()), before, "{from} in the recovery file");
            run(&mut s, "bclose", json!({ "save": true }));
            let mut expected = NAMES.map(|n| if n == from { to } else { n });
            expected.sort_unstable();
            for (file, d) in saved(&s) {
                assert_eq!(picture(&d), before, "{from} in {file}");
                assert_eq!(names(&d), expected, "{file}");
            }
            // One step of the drawing, that goes back to the old name.
            run(&mut s, "undo", json!({}));
            assert_eq!(picture(s.doc().unwrap()), before);
            assert_eq!(names(s.doc().unwrap()), NAMES);
        }
    }
}

/// Undone in the editor, also after a BSAVE, the rename is undone in the drawing.
#[test]
fn an_undone_rename_leaves_the_drawing_as_it_was() {
    for bsave in [false, true] {
        let mut s = editing_door();
        let before = picture(s.state().unwrap().drawing());
        rename(&mut s, "block", "DOOR", "PORTAL");
        rename(&mut s, "layer", "WALLS", "BRICK");
        if bsave {
            run(&mut s, "bsave", json!({}));
        }
        for _ in 0..2 {
            run(&mut s, "undo", json!({}));
        }
        run(&mut s, "bclose", json!({ "save": true }));
        assert_eq!(picture(s.doc().unwrap()), before);
        assert_eq!(names(s.doc().unwrap()), NAMES);
    }
}

#[test]
fn purge_in_the_editor_keeps_what_the_drawing_uses() {
    let mut s = editing_door();
    // Only model space uses them.
    run(&mut s, "bclose", json!({ "save": false }));
    s.doc_mut().unwrap().layouts[0].entities = EntityStore::new();
    run(&mut s, "bedit", json!({ "name": "DOOR" }));
    let before = picture(s.state().unwrap().drawing());
    for name in ["blocks", "layers"] {
        run(&mut s, "purge", json!({ "type": name }));
    }
    run(&mut s, "bclose", json!({ "save": true }));
    for (file, d) in saved(&s) {
        assert_eq!(picture(&d), before, "{file}");
        assert_eq!(names(&d), NAMES, "{file}");
    }
}

/// LAYDEL erases the objects on the layer everywhere in the drawing, not the layer alone.
#[test]
fn a_layer_deleted_in_the_editor_takes_the_objects_of_the_drawing_along() {
    let mut s = editing_door();
    run(&mut s, "laydel", json!({ "name": "WALLS" }));
    run(&mut s, "bclose", json!({ "save": true }));
    let d = s.doc().unwrap();
    assert!(d.layer("WALLS").is_none());
    assert!(picture(d).iter().all(|lines| lines.iter().map(|(length, _)| *length).eq([9.0, 7.0])), "{:?}", picture(d));
}

/// The edited block's objects are in the editor's model space and in the block table: LAYDEL and
/// LAYMRG reach both copies and count the object once, beside those of the rest of the drawing.
#[test]
fn an_object_of_the_edited_block_is_counted_once_when_its_layer_goes() {
    for (cmd, params, count) in [("laydel", json!({ "name": "WOOD" }), "erased"), ("laymrg", json!({ "from": "WOOD", "to": "GLASS" }), "moved")] {
        for elsewhere in [false, true] {
            let mut s = editing_door();
            if elsewhere {
                run(&mut s, "bclose", json!({ "save": false }));
                line(&mut s, 4.0, "WOOD");
                run(&mut s, "bedit", json!({ "name": "DOOR" }));
            }
            let r = run(&mut s, cmd, params.clone());
            assert_eq!(r[count].as_u64(), Some(1 + u64::from(elsewhere)), "elsewhere: {elsewhere}, {r}");
            let d = s.doc().unwrap();
            let mut left = d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter()));
            assert!(left.all(|e| e.common.layer != "WOOD"), "{cmd}: a copy is still on the layer");
        }
    }
}

/// The group and the constraint go with their objects when the editor closes, and stay when an Undo after BSAVE
/// brings the objects back.
#[test]
fn a_layer_deleted_in_the_editor_leaves_no_group_or_constraint_without_its_objects() {
    for undo in [true, false] {
        let mut s = editing_door();
        run(&mut s, "bclose", json!({ "save": false }));
        let [a, b, c] = ["WALLS", "GLASS", "GLASS"].map(|layer| line(&mut s, 4.0, layer)[0].clone());
        run(&mut s, "group", json!({ "name": "PAIR", "handles": [a, b, c] }));
        run(&mut s, "gcequal", json!({ "h1": a, "h2": b }));
        run(&mut s, "bedit", json!({ "name": "DOOR" }));
        run(&mut s, "laydel", json!({ "name": "WALLS" }));
        run(&mut s, "bsave", json!({}));
        if undo {
            run(&mut s, "undo", json!({}));
        }
        run(&mut s, "bclose", json!({ "save": true }));
        let d = s.doc().unwrap();
        assert!(d.groups[0].members.iter().all(|h| d.entity(*h).is_some()));
        assert_eq!((d.groups[0].members.len(), d.constraints.len()), if undo { (3, 1) } else { (2, 0) });
    }
}

/// BSAVEAS after a rename leaves the renamed block beside the copy, and an undo back to before the
/// rename loses neither, also when the copy got the name the block had then, in capitals or not.
#[test]
fn bsaveas_after_a_rename_keeps_both_blocks() {
    for (copy, bsave) in [("GATE", false), ("GATE", true), ("DOOR", false), ("DOOR", true), ("door", true)] {
        for undo in [false, true] {
            let mut s = editing_door();
            let before = picture(s.state().unwrap().drawing());
            rename(&mut s, "block", "DOOR", "PORTAL");
            rename(&mut s, "layer", "WOOD", "OAK");
            if bsave {
                run(&mut s, "bsave", json!({}));
            }
            line(&mut s, 3.0, "OAK");
            run(&mut s, "bsaveas", json!({ "name": copy }));
            if undo {
                // The line, its layer and the two renames.
                for _ in 0..4 {
                    run(&mut s, "undo", json!({}));
                }
                line(&mut s, 3.0, "WOOD");
            }
            run(&mut s, "bclose", json!({ "save": true }));
            let d = s.doc().unwrap();
            assert_eq!(picture(d), before, "{copy}, undo: {undo}");
            let copies = d.blocks.values().filter(|b| lines(d, &b.entities).iter().map(|(length, _)| *length).eq([9.0, 3.0]));
            assert_eq!(copies.count(), 1, "{copy}, undo: {undo}");
            let mut names: Vec<String> = names(d).iter().map(|n| n.to_uppercase()).collect();
            names.dedup();
            assert_eq!(names.len(), NAMES.len() + 1, "{names:?}");
        }
    }
}

/// PURGE leaves the edited block, also one that nothing uses, so what it is made of keeps up.
#[test]
fn an_unused_block_open_in_the_editor_is_not_purged() {
    let mut s = editing_door();
    run(&mut s, "bclose", json!({ "save": false }));
    let line = line(&mut s, 4.0, "WOOD");
    run(&mut s, "block", json!({ "name": "SPARE", "base": [0, 0], "handles": line, "keep": "delete" }));
    run(&mut s, "bedit", json!({ "name": "SPARE" }));
    run(&mut s, "purge", json!({ "type": "blocks" }));
    rename(&mut s, "layer", "WOOD", "OAK");
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    run(&mut s, "bclose", json!({ "save": true }));
    let d = s.doc().unwrap();
    let spare = lines(d, &d.blocks["SPARE"].entities);
    assert_eq!(spare, lines(d, &d.blocks["GATE"].entities));
    assert_eq!(spare[0].1, format!("{:?}", d.layer("OAK").map(|l| l.color)));
}

/// A new block saved under another name goes on under that name, though the first was never saved.
#[test]
fn a_new_block_saved_under_another_name_is_edited_under_it() {
    let mut s = editing_door();
    run(&mut s, "bclose", json!({ "save": false }));
    run(&mut s, "bedit", json!({ "name": "NEW", "create": true }));
    line(&mut s, 3.0, "WOOD");
    run(&mut s, "bsaveas", json!({ "name": "GATE" }));
    assert_eq!(s.state().unwrap().block_editor(), Some("GATE"));
    line(&mut s, 4.0, "WOOD");
    run(&mut s, "bclose", json!({ "save": true }));
    let d = s.doc().unwrap();
    assert!(d.block("NEW").is_none());
    assert_eq!(d.blocks["GATE"].entities.len(), 2);
}

/// A new block is not in the drawing until it is saved, but its name is taken: a block renamed to
/// it was overwritten by the save.
#[test]
fn the_name_of_a_new_block_is_taken_before_it_is_saved() {
    let mut s = editing_door();
    run(&mut s, "bclose", json!({ "save": false }));
    let before = picture(s.doc().unwrap());
    run(&mut s, "bedit", json!({ "name": "NEW", "create": true }));
    run(&mut s, "circle", json!({ "center": [0, 0], "radius": 2 }));
    let renamed = ["NEW", "new"].map(|to| s.execute("rename", &json!({ "table": "block", "from": "DOOR", "to": to })).is_ok());
    run(&mut s, "bclose", json!({ "save": true }));
    let d = s.doc().unwrap();
    assert_eq!(picture(d), before);
    assert_eq!(renamed, [false; 2]);
    assert!(d.block("NEW").is_some_and(|b| b.entities.iter().any(|e| matches!(e.kind, EntityKind::Circle(_)))));
}

/// The drawing's own objects are in no list and no file of the editor.
#[test]
fn the_editor_shows_and_writes_only_what_is_in_it() {
    let mut s = editing_door();
    let own = s.state().unwrap().drawing().model.iter().next().unwrap().handle.hex();
    s.cmdline(&format!("(setq found (handent \"{own}\") r (tblnext \"BLOCK\" T) names nil)")).unwrap();
    s.cmdline("(while r (setq names (cons (cdr (assoc 2 r)) names) r (tblnext \"BLOCK\")))").unwrap();
    s.cmdline("(list found names)").unwrap();
    assert_eq!(s.log.last().unwrap(), "(nil (\"WINDOW\" \"DOOR\"))");
    crate::refedit_xref::hooks();
    cadcraft_engine::cmd::file::set_object_records(cadcraft_io::object_records);
    s.cmdline("(list (tblobjname \"BLOCK\" \"WINDOW\") (tblobjname \"BLOCK\" (strcat \"*\" (chr 1) \"Drawing\")))").unwrap();
    let found = s.log.last().unwrap();
    assert!(found.contains("Entity name") && found.ends_with(" nil)"), "{found}");
    let dir = TempDir::new("block-editor-names");
    let hidden = json!({ "path": dir.path_str("hidden.dxf"), "name": "*\u{1}Drawing" });
    assert!(s.execute("wblock", &hidden).is_err());
    assert!(s.execute("bedit", &json!({ "name": "*\u{1}Drawing", "create": true })).is_err());
    for command in ["insert", "minsert"] {
        // One `*` in front of a name asks for its objects instead of a reference.
        assert!(s.execute(command, &json!({ "name": "**\u{1}Drawing", "at": [0, 0] })).is_err(), "{command}");
    }
    for (command, name) in [("export", "export.dxf"), ("wblock", "whole.dxf"), ("wblock", "objects.dxf")] {
        let path = dir.path_str(name);
        let mut p = json!({ "path": path });
        if name == "whole.dxf" {
            p["name"] = json!("*");
        } else if name == "objects.dxf" {
            p["handles"] = json!([s.doc().unwrap().model.iter().next().unwrap().handle.hex()]);
        }
        run(&mut s, command, p);
        let back = cadcraft_io::read(&std::fs::read(&path).unwrap(), name).unwrap();
        assert!(names(&back).iter().all(|n| !n.starts_with('*')), "{name}: {:?}", names(&back));
        assert_eq!(back.model.len(), 1, "{name}");
    }
}

/// A switch that saves goes by the names the save gives the blocks, one that discards by those the drawing has.
#[test]
fn bedit_switches_to_the_names_the_drawing_will_have() {
    for (from, to, refused) in [("DOOR", "GATE", &[("DOOR", true)][..]), ("WINDOW", "GLAZING", &[("WINDOW", true), ("GLAZING", false)])] {
        let mut s = editing_door();
        rename(&mut s, "block", from, to);
        let before = s.state().unwrap().drawing().clone();
        for &(name, save) in refused {
            for check in [true, false] {
                assert!(s.execute("bedit", &json!({ "name": name, "save": save, "check": check })).is_err(), "{name}");
            }
            // Refused, the editor is as it was.
            assert!(s.state().unwrap().block_unsaved(), "{name}");
            assert!(std::sync::Arc::ptr_eq(&before, s.state().unwrap().drawing()), "{name}");
        }
    }
    let mut s = editing_door();
    rename(&mut s, "block", "WINDOW", "GLAZING");
    run(&mut s, "bedit", json!({ "name": "GLAZING", "save": true }));
    assert_eq!(s.state().unwrap().block_editor(), Some("GLAZING"));
}

/// The comparison is a drawing without an editor to take the drawing's own objects out of it.
#[test]
fn a_comparison_exported_from_the_editor_has_only_what_is_in_it() {
    let mut s = editing_door();
    let other = cadcraft_io::write(&Drawing::new_metric(), "other.dxf").unwrap();
    crate::refedit_xref::hooks();
    let dir = TempDir::new("block-editor-compare");
    let path = dir.file("other.dxf", other);
    run(&mut s, "compare", json!({ "path": path }));
    run(&mut s, "compareexport", json!({}));
    assert!(s.state().unwrap().block_editor().is_none());
    for (what, d) in saved(&s) {
        assert_eq!(d.model.len(), 1, "{what}");
        assert!(names(&d).iter().all(|n| !n.starts_with('*')), "{what}: {:?}", names(&d));
    }
}

/// A routine is one step, from before the BSAVEAS and the RENAME in it: undone, the editor still
/// has the copy, and the layer has its old name in both blocks.
#[test]
fn a_routine_with_a_bsaveas_and_a_rename_is_undone_as_one_step() {
    let mut s = editing_door();
    s.cmdline("(progn (command \"_.BSAVEAS\" \"GATE\") (command \"_.-RENAME\" \"_LA\" \"WOOD\" \"OAK\"))").unwrap();
    assert!(s.doc().unwrap().layers.iter().any(|l| l.name == "OAK"));
    s.undo().unwrap();
    assert_eq!(s.state().unwrap().block_editor(), Some("GATE"));
    line(&mut s, 3.0, "WOOD");
    run(&mut s, "bclose", json!({ "save": true }));
    for (file, d) in saved(&s) {
        let of = |name: &str| lines(&d, &d.block(name).unwrap().entities);
        let (door, gate) = (of("DOOR"), of("GATE"));
        assert_eq!((door.len(), gate.len()), (1, 2), "{file}");
        // One colour: a line on a layer the drawing has not would have none.
        assert!(gate.iter().all(|l| l.1 == door[0].1 && l.1 != "None"), "{file}: {door:?} {gate:?}");
        assert!(!names(&d).contains(&"OAK"), "{file}");
    }
}
