//! A layer name made by a command never starts or ends with a space: AutoCAD 2025 refuses to open
//! a DXF with such a layer (as reported in issue #4385). A name a file already holds is kept as it
//! is, so that no two layers are merged, and reading the file says so.

use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::Layer;
use cadcraft_engine::{Input, Session};
use serde_json::json;

/// What `entmake` and `entmod` need, installed by the app: a test can't count on another one.
fn codec() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
}

fn layers(s: &Session) -> Vec<String> {
    s.doc().unwrap().layers.iter().map(|l| l.name.clone()).collect()
}

fn line(s: &mut Session) -> String {
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

/// The layer of every object in model space.
fn object_layers(s: &Session) -> Vec<String> {
    s.doc().unwrap().model.iter().map(|e| e.common.layer.clone()).collect()
}

/// No layer and no object names a layer with edge spaces, and DEMO is there once.
fn assert_demo(s: &Session, context: &str) {
    for n in layers(s).iter().chain(&object_layers(s)) {
        assert_eq!(n.trim(), n, "{context}: {:?}", layers(s));
    }
    assert_eq!(layers(s).iter().filter(|n| n.eq_ignore_ascii_case("DEMO")).count(), 1, "{context}: {:?}", layers(s));
}

#[test]
fn layer_new_drops_edge_spaces_before_checking_for_a_duplicate() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "DEMO ", "current": true })).unwrap();
    line(&mut s);
    assert_demo(&s, "layer.new");
    assert_eq!(s.doc().unwrap().header.str("CLAYER", ""), "DEMO");
    assert_eq!(object_layers(&s), ["DEMO"]);
    let e = s.execute("layer.new", &json!({ "name": " demo" })).unwrap_err().to_string();
    assert!(e.contains("already exists"), "{e}");
    // A space inside a name is part of it; a name of spaces only is no name.
    s.execute("layer.new", &json!({ "name": " Door swings " })).unwrap();
    assert!(layers(&s).iter().any(|n| n == "Door swings"), "{:?}", layers(&s));
    assert!(s.execute("layer.new", &json!({ "name": "   " })).is_err());
}

#[test]
fn renaming_drops_edge_spaces() {
    for (cmd, params) in
        [("layer.set", json!({ "name": "A", "newName": " DEMO " })), ("rename", json!({ "table": "layer", "from": "A", "to": " DEMO " }))]
    {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A", "current": true })).unwrap();
        line(&mut s);
        s.execute(cmd, &params).unwrap();
        assert_demo(&s, cmd);
        assert_eq!(object_layers(&s), ["DEMO"], "{cmd}");
    }
    // The new name is compared without its spaces, so it can't become a second DEMO.
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    s.execute("layer.new", &json!({ "name": "DEMO" })).unwrap();
    assert!(s.execute("rename", &json!({ "table": "layer", "from": "A", "to": "DEMO " })).is_err());
    assert!(layers(&s).iter().any(|n| n == "A"));
}

#[test]
fn a_command_that_makes_a_layer_for_an_object_drops_edge_spaces() {
    let routes: [(&str, fn(&mut Session, String)); 4] = [
        ("laymch", |s, h| {
            s.execute("laymch", &json!({ "handles": [h], "layer": "DEMO " })).unwrap();
        }),
        ("properties.set", |s, h| {
            s.execute("properties.set", &json!({ "handles": [h], "layer": " DEMO" })).unwrap();
        }),
        ("chprop", |s, h| {
            s.execute("chprop", &json!({ "handles": [h], "layer": "DEMO " })).unwrap();
        }),
        ("copytolayer", |s, h| {
            s.execute("copytolayer", &json!({ "handles": [h], "layer": "DEMO " })).unwrap();
        }),
    ];
    for (route, run) in routes {
        let mut s = Session::new();
        let h = line(&mut s);
        run(&mut s, h);
        assert_demo(&s, route);
        assert!(object_layers(&s).iter().any(|n| n == "DEMO"), "{route}: {:?}", object_layers(&s));
    }
}

#[test]
fn a_blank_layer_for_objects_is_refused_and_changes_nothing() {
    for cmd in ["laymch", "properties.set", "chprop", "copytolayer"] {
        let mut s = Session::new();
        let h = line(&mut s);
        line(&mut s);
        s.execute("u", &json!({})).unwrap();
        let before = (layers(&s), object_layers(&s), s.state().unwrap().undo.len(), s.state().unwrap().redo.len());
        assert!(before.3 > 0, "something to redo");
        assert!(s.execute(cmd, &json!({ "handles": [h], "layer": "  " })).is_err(), "{cmd}");
        let after = (layers(&s), object_layers(&s), s.state().unwrap().undo.len(), s.state().unwrap().redo.len());
        assert_eq!(after, before, "{cmd}");
    }
}

/// CLAYER and LISP name the layer of objects too.
#[test]
fn a_blank_current_layer_is_refused() {
    let mut s = Session::new();
    assert!(s.execute("setvar", &json!({ "name": "CLAYER", "value": "  " })).is_err());
    line(&mut s);
    assert!(layers(&s).iter().all(|n| !n.trim().is_empty()), "{:?}", layers(&s));
    assert_eq!(object_layers(&s), ["0"]);
}

#[test]
fn a_blank_lisp_layer_makes_no_layer() {
    codec();
    let mut s = Session::new();
    line(&mut s);
    line(&mut s);
    let value = |s: &mut Session, code: &str| s.execute("lisp", &json!({ "code": code })).unwrap()["value"].as_str().unwrap().to_string();
    assert_eq!(value(&mut s, r#"(entmake '((0 . "LINE") (8 . "  ") (10 0 0 0) (11 5 0 0)))"#), "nil");
    assert_eq!(value(&mut s, r#"(setq e (entget (entlast))) (entmod (subst '(8 . "  ") (assoc 8 e) e))"#), "nil");
    // `textbox` puts nothing on a layer: a blank one doesn't matter to it.
    assert_ne!(value(&mut s, r#"(textbox '((0 . "TEXT") (1 . "abc") (8 . "  ")))"#), "nil");
    assert!(layers(&s).iter().all(|n| !n.trim().is_empty()), "{:?}", layers(&s));
    assert_eq!(object_layers(&s), ["0", "0"]);
}

/// The commands that look for objects by layer take the name `layer.new` was given.
#[test]
fn a_layer_filter_finds_the_layer_a_spaced_name_made() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "DEMO ", "current": true })).unwrap();
    // A circle and a text on the current layer, then what each filter finds for `name`.
    let draw = |s: &mut Session| {
        s.execute("circle", &json!({ "center": [0, 0], "radius": 5 })).unwrap();
        s.execute("text", &json!({ "at": [0, 0], "text": "NOTE", "height": 1 })).unwrap();
    };
    let found = |s: &mut Session, name: &str| {
        let filter = json!({ "layer": name });
        assert_eq!(s.execute("entities", &filter).unwrap()["count"], 2, "{name:?}");
        assert_eq!(s.execute("texts", &filter).unwrap()["count"], 1, "{name:?}");
        assert_eq!(s.execute("shapes", &filter).unwrap()["count"], 1, "{name:?}");
        assert_eq!(s.execute("qselect", &filter).unwrap()["selected"], 2, "{name:?}");
    };
    draw(&mut s);
    found(&mut s, "DEMO ");

    // A file's spaced layer is found by its own name, letters beyond ASCII included, and not
    // swapped for the layer without the space.
    let d = s.doc_mut().unwrap();
    d.layers.push(Layer::new("MÀN"));
    d.layers.push(Layer::new("MÀN "));
    s.execute("layer.current", &json!({ "name": "MÀN " })).unwrap();
    draw(&mut s);
    found(&mut s, "MÀN ");
}

/// A drawing whose only DEMO layer is one a file named with a space.
#[test]
fn a_file_s_spaced_layer_is_taken_as_written_and_can_be_renamed_to_the_trimmed_name() {
    let mut s = Session::new();
    s.doc_mut().unwrap().layers.push(Layer::new("DEMO "));
    s.execute("layer.current", &json!({ "name": "DEMO " })).unwrap();
    line(&mut s);
    let before = layers(&s);
    let e = s.execute("layer.new", &json!({ "name": "DEMO " })).unwrap_err().to_string();
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(layers(&s), before);
    // The repair reported in issue #4385.
    s.execute("rename", &json!({ "table": "layer", "from": "DEMO ", "to": "DEMO" })).unwrap();
    assert_demo(&s, "rename");
    assert_eq!(object_layers(&s), ["DEMO"]);
}

#[test]
fn dimlayer_and_lisp_drop_edge_spaces() {
    codec();
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "DIMLAYER", "value": "DEMO " })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    assert_demo(&s, "DIMLAYER");
    assert_eq!(object_layers(&s), ["DEMO"]);

    for code in [
        r#"(entmake '((0 . "LINE") (8 . "DEMO ") (10 0 0 0) (11 5 0 0)))"#,
        r#"(entmake '((0 . "LINE") (10 0 0 0) (11 5 0 0)))
           (setq e (entget (entlast)))
           (entmod (subst '(8 . " DEMO") (assoc 8 e) e))"#,
        r#"(entmake '((0 . "BLOCK") (2 . "B") (70 . 0) (10 0 0 0)))
           (entmake '((0 . "LINE") (8 . "DEMO ") (10 0 0 0) (11 5 0 0)))
           (entmake '((0 . "ENDBLK")))"#,
        r#"(command "_.-layer" "_new" "DEMO " "")"#,
    ] {
        let mut s = Session::new();
        s.execute("lisp", &json!({ "code": code })).unwrap();
        assert_demo(&s, code);
        let d = s.doc().unwrap();
        for e in d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter())) {
            assert_eq!(e.common.layer.trim(), e.common.layer, "{code}");
        }
    }
}

#[test]
fn dash_layer_new_make_and_rename_drop_edge_spaces() {
    // A name submitted whole, as a dialog-like front end submits it (a typed line is split at
    // spaces before the prompt sees it). These prompts already trimmed.
    for (option, names) in [("n", vec![" DEMO "]), ("m", vec![" DEMO "]), ("r", vec!["0x", " DEMO "])] {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "0x" })).unwrap();
        s.cmdline("-layer").unwrap();
        s.cmdline(option).unwrap();
        for n in &names {
            s.input(Input::Text((*n).into())).unwrap();
        }
        s.input(Input::Enter).unwrap();
        assert_demo(&s, option);
    }
}

/// A drawing with a layer "DEMO " as another program's file can hold, beside "DEMO", and a line on
/// each.
fn spaced_file() -> Vec<u8> {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "DEMO", "current": true })).unwrap();
    line(&mut s);
    let d = s.doc_mut().unwrap();
    d.layers.push(Layer::new("DEMO "));
    line(&mut s);
    let second = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(second, |e| e.common.layer = "DEMO ".into()).unwrap();
    cadcraft_io::write(s.doc().unwrap(), "a.dxf").unwrap()
}

#[test]
fn a_name_read_from_a_file_is_kept_apart_and_reported() {
    let d = cadcraft_io::read(&spaced_file(), "a.dxf").unwrap();
    let mut s = Session::new();
    *s.doc_mut().unwrap() = d;
    assert_eq!(layers(&s).iter().filter(|n| n.trim() == "DEMO").count(), 2, "{:?}", layers(&s));
    assert_eq!(object_layers(&s), ["DEMO", "DEMO "]);
    assert!(s.doc().unwrap().read_notes.iter().any(|n| n.contains("with a space")), "{:?}", s.doc().unwrap().read_notes);
    // Naming the layer as the file has it still reaches it; renaming it to the other one's name is refused.
    s.execute("layer.set", &json!({ "name": "DEMO ", "color": 1 })).unwrap();
    assert!(s.execute("rename", &json!({ "table": "layer", "from": "DEMO ", "to": "DEMO " })).is_err());
    let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    s.execute("laymch", &json!({ "handles": [h], "layer": "DEMO " })).unwrap();
    assert_eq!(object_layers(&s), ["DEMO ", "DEMO "]);
    // A free name is the repair.
    s.execute("rename", &json!({ "table": "layer", "from": "DEMO ", "to": "DEMO2" })).unwrap();
    assert_eq!(object_layers(&s), ["DEMO2", "DEMO2"]);
    assert!(layers(&s).iter().all(|n| n.trim() == n), "{:?}", layers(&s));
}

#[test]
fn setting_the_current_layer_variable_drops_edge_spaces() {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "CLAYER", "value": "DEMO " })).unwrap();
    line(&mut s);
    assert_demo(&s, "setvar");
    s.execute("lisp", &json!({ "code": r#"(setvar "CLAYER" " DEMO")"# })).unwrap();
    line(&mut s);
    assert_demo(&s, "lisp setvar");
}

#[test]
fn the_name_given_to_layer_new_still_finds_the_layer() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "DEMO " })).unwrap();
    s.execute("layer.set", &json!({ "name": "DEMO ", "color": 1 })).unwrap();
    s.execute("layer.current", &json!({ "name": "DEMO " })).unwrap();
    assert_eq!(s.doc().unwrap().header.str("CLAYER", ""), "DEMO");
}

#[test]
fn merging_and_deleting_a_spaced_layer_of_a_file_leaves_the_other_one() {
    for (cmd, params) in [("laydel", json!({ "names": ["DEMO "] })), ("laymrg", json!({ "from": ["DEMO "], "to": "DEMO" }))] {
        let mut s = Session::new();
        *s.doc_mut().unwrap() = cadcraft_io::read(&spaced_file(), "a.dxf").unwrap();
        s.execute("layer.current", &json!({ "name": "0" })).unwrap();
        s.execute(cmd, &params).unwrap();
        assert!(layers(&s).iter().any(|n| n == "DEMO"), "{cmd}: {:?}", layers(&s));
        assert!(!layers(&s).iter().any(|n| n == "DEMO "), "{cmd}: {:?}", layers(&s));
        assert!(object_layers(&s).iter().all(|n| n == "DEMO"), "{cmd}: {:?}", object_layers(&s));
    }
}

/// The layer picked at the prompt is renamed while LAYDEL or LAYMRG asks: nothing is done to the
/// layer that has its name without the space.
#[test]
fn a_layer_gone_while_the_question_waits_is_not_swapped_for_its_trimmed_name() {
    for cmd in ["laydel", "laymrg"] {
        let mut s = Session::new();
        *s.doc_mut().unwrap() = cadcraft_io::read(&spaced_file(), "a.dxf").unwrap();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        s.execute("layer.current", &json!({ "name": "0" })).unwrap();
        let spaced = s.doc().unwrap().model.iter().last().unwrap().handle;
        s.start(cmd).unwrap();
        if cmd == "laymrg" {
            // A is merged into the picked layer.
            s.input(Input::Keyword("Name".into())).unwrap();
            s.input(Input::Text("A".into())).unwrap();
            s.input(Input::Enter).unwrap();
            s.input(Input::Pick(vec![spaced])).unwrap();
        } else {
            s.input(Input::Pick(vec![spaced])).unwrap();
            s.input(Input::Enter).unwrap();
        }
        s.execute("rename", &json!({ "table": "layer", "from": "DEMO ", "to": "B" })).unwrap();
        s.log.clear();
        s.cmdline("y").unwrap();
        assert!(s.running.is_none(), "{cmd}: {}", s.prompt_text());
        assert_eq!(object_layers(&s), ["DEMO", "B"], "{cmd}");
        assert!(layers(&s).iter().any(|n| n == "A"), "{cmd}: {:?}", layers(&s));
        assert!(s.log.iter().any(|l| l.contains("no layer")), "{cmd}: {:?}", s.log);
    }
}

#[test]
fn a_dwg_with_a_spaced_layer_name_warns_too() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = cadcraft_io::read(&spaced_file(), "a.dxf").unwrap();
    let dwg = cadcraft_io::write(&d, "a.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "a.dwg").unwrap();
    assert!(back.read_notes.iter().any(|n| n.contains("with a space")), "{:?}", back.read_notes);
}

#[test]
fn the_current_layer_variable_named_with_a_dollar_follows_the_same_rule() {
    for name in ["$CLAYER", "$$clayer"] {
        let mut s = Session::new();
        assert!(s.execute("setvar", &json!({ "name": name, "value": "  " })).is_err(), "{name}");
        s.execute("setvar", &json!({ "name": name, "value": "DEMO " })).unwrap();
        line(&mut s);
        assert_demo(&s, name);
    }
}

/// A member of a block `entmake` is defining was put on a file's "DEMO ", which is renamed before
/// the ENDBLK: ending the definition doesn't bring the spaced layer back.
#[test]
fn ending_a_block_definition_does_not_bring_a_spaced_layer_back() {
    codec();
    let mut s = Session::new();
    *s.doc_mut().unwrap() = cadcraft_io::read(&spaced_file(), "a.dxf").unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    let begin = r#"(entmake '((0 . "BLOCK") (2 . "BL") (70 . 0) (10 0 0 0)))
        (entmake '((0 . "LINE") (8 . "DEMO ") (10 0 0 0) (11 5 0 0)))"#;
    s.execute("lisp", &json!({ "code": begin })).unwrap();
    s.execute("rename", &json!({ "table": "layer", "from": "DEMO ", "to": "B" })).unwrap();
    s.execute("lisp", &json!({ "code": r#"(entmake '((0 . "ENDBLK")))"# })).unwrap();
    assert!(!layers(&s).iter().any(|n| n == "DEMO "), "{:?}", layers(&s));
    let members: Vec<String> = s.doc().unwrap().block("BL").unwrap().entities.iter().map(|e| e.common.layer.clone()).collect();
    assert_eq!(members, ["DEMO"]);
}

/// A blank name is only good for a layer the drawing holds: one that has gone when the definition
/// ends isn't made again, and the block isn't added.
#[test]
fn ending_a_block_definition_does_not_bring_a_blank_layer_back() {
    codec();
    let mut s = Session::new();
    // As a file's layer comes in, under its own name.
    s.doc_mut().unwrap().ensure_layer("  ");
    let begin = r#"(entmake '((0 . "BLOCK") (2 . "BL") (70 . 0) (10 0 0 0)))
        (entmake '((0 . "LINE") (8 . "  ") (10 0 0 0) (11 5 0 0)))"#;
    s.execute("lisp", &json!({ "code": begin })).unwrap();
    s.doc_mut().unwrap().layers.retain(|l| l.name != "  ");
    s.execute("lisp", &json!({ "code": r#"(entmake '((0 . "ENDBLK")))"# })).unwrap();
    assert!(!layers(&s).iter().any(|n| n.trim().is_empty()), "{:?}", layers(&s));
    assert!(s.doc().unwrap().block("BL").is_none());
}

/// A command that removes layers takes a name only as the drawing spells it: a request for "DEMO "
/// sent twice must not remove "DEMO " and then "DEMO".
#[test]
fn a_removal_sent_twice_does_not_reach_the_trimmed_name() {
    for (cmd, params) in
        [("laydel", json!({ "names": ["DEMO "] })), ("laymrg", json!({ "from": ["DEMO "], "to": "0" })), ("layer.delete", json!({ "name": "DEMO " }))]
    {
        let mut s = Session::new();
        let d = s.doc_mut().unwrap();
        d.ensure_layer("DEMO ");
        d.ensure_layer("DEMO");
        s.execute(cmd, &params).unwrap();
        let again = s.execute(cmd, &params).expect_err(cmd).to_string();
        assert!(again.contains("name it without the spaces"), "{cmd}: {again}");
        let left = layers(&s);
        assert!(left.iter().any(|n| n == "DEMO") && !left.iter().any(|n| n == "DEMO "), "{cmd}: {left:?}");
    }
}

/// A list's layer is kept as written while its block is being defined: the drawing's layer of
/// that exact name at ENDBLK is the one the member goes on.
#[test]
fn a_block_member_keeps_the_layer_name_it_was_listed_with_until_the_block_ends() {
    codec();
    let mut s = Session::new();
    s.doc_mut().unwrap().ensure_layer("DEMO");
    let begin = r#"(entmake '((0 . "BLOCK") (2 . "BL") (70 . 0) (10 0 0 0)))
        (entmake '((0 . "LINE") (8 . "DEMO ") (10 0 0 0) (11 5 0 0)))"#;
    s.execute("lisp", &json!({ "code": begin })).unwrap();
    // As a file's layer comes in, under its own name.
    s.doc_mut().unwrap().ensure_layer("DEMO ");
    s.execute("lisp", &json!({ "code": r#"(entmake '((0 . "ENDBLK")))"# })).unwrap();
    let members: Vec<String> = s.doc().unwrap().block("BL").unwrap().entities.iter().map(|e| e.common.layer.clone()).collect();
    assert_eq!(members, ["DEMO "]);
}

#[test]
fn inverting_the_other_layers_finds_the_layer_a_spaced_name_made() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "DEMO " })).unwrap();
    s.execute("layer.invertothers", &json!({ "name": "DEMO ", "property": "on" })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.layer("DEMO").unwrap().on);
    assert!(!d.layer("0").unwrap().on);
}

/// The Name option of LAYDEL takes a name as typed when a file's layer has it, not its twin.
#[test]
fn a_spaced_name_typed_at_the_name_prompt_takes_the_spaced_layer() {
    let mut s = Session::new();
    *s.doc_mut().unwrap() = cadcraft_io::read(&spaced_file(), "a.dxf").unwrap();
    s.execute("layer.current", &json!({ "name": "0" })).unwrap();
    s.start("laydel").unwrap();
    s.input(Input::Keyword("Name".into())).unwrap();
    s.input(Input::Text("DEMO ".into())).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("y").unwrap();
    assert_eq!(object_layers(&s), ["DEMO"]);
    assert!(!layers(&s).iter().any(|n| n == "DEMO "), "{:?}", layers(&s));
}

/// The layer `properties.set` would make is the trimmed one, so that is the name checked against
/// layers that differ only in letter case. The plain lookup ignores the case of ASCII letters
/// only, so the pair here differs in an `é`.
#[test]
fn a_spaced_name_in_another_case_does_not_make_a_second_layer() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "démo" })).unwrap();
    let h = line(&mut s);
    let before = layers(&s);
    let e = s.execute("properties.set", &json!({ "handles": [h], "layer": "DÉMO " })).unwrap_err().to_string();
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(layers(&s), before);
}
