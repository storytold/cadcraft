//! -LAYER: the command-line option loop runs the layer commands and ends on Enter.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Lineweight};
use serde_json::json;

#[test]
fn make_and_color_then_the_next_command_runs() {
    let mut s = Session::new();
    s.script("-LAYER M Walls C 1 Walls\n\nLINE 0,0 10,0\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let d = s.doc().unwrap();
    let walls = d.layer("Walls").expect("Walls created");
    assert_eq!(walls.color, cadcraft_color::Color::Index(1));
    assert_eq!(d.header.str("CLAYER", "0"), "Walls");
    let lines: Vec<_> = d.model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).collect();
    assert_eq!(lines.len(), 1, "{:?}", s.log);
    assert_eq!(lines[0].common.layer, "Walls");
    // The whole -LAYER session is one undo step.
    assert_eq!(s.state().unwrap().undo.len(), 2);
    s.undo().unwrap();
    s.undo().unwrap();
    assert!(s.doc().unwrap().layer("Walls").is_none());
}

#[test]
fn options_reach_every_layer_property() {
    let mut s = Session::new();
    s.cmdline("linetype {\"load\": \"DASHED\"}").unwrap();
    s.cmdline("-LAYER").unwrap();
    assert!(
        s.prompt_text().contains(
            "[?/Make/Set/New/Rename/ON/OFF/Color/Ltype/LWeight/TRansparency/MATerial/Plot/Freeze/Thaw/LOck/Unlock/stAte/Description/rEconcile]"
        ),
        "{}",
        s.prompt_text()
    );
    // MATerial is not available yet and must not swallow the next option.
    let script =
        "N A,B\nMAT\nS A\nF A\nF B\nLO B\nOFF A\nY\nTR 50 B\nLW 0.3 B\nP N B\nL NOPE\nL DASHED B\nC T 10,20,30 B\nD\nnote here\nB\nR B C\n?\n\n\n";
    s.script(script).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let d = s.doc().unwrap();
    assert_eq!(d.header.str("CLAYER", "0"), "A");
    let a = d.layer("A").unwrap();
    assert!(!a.on, "the current layer is turned off after Yes");
    assert!(!a.frozen, "the current layer cannot be frozen");
    assert!(d.layer("B").is_none(), "B was renamed");
    let c = d.layer("C").unwrap();
    assert!(c.frozen && c.locked && !c.plot);
    assert_eq!(c.transparency, 50);
    assert_eq!(c.lineweight, Lineweight::Mm100(30));
    assert_eq!(c.linetype, "DASHED", "NOPE is refused and DASHED applied: {:?}", s.log);
    assert_eq!(c.color, cadcraft_color::Color::True(cadcraft_color::Rgb(10, 20, 30)));
    assert_eq!(c.description, "note here");
    assert!(s.log.iter().any(|l| l.contains("not available yet")));
    assert!(s.log.iter().any(|l| l.contains("NOPE")));
}

#[test]
fn layer_commands_reject_unloaded_linetypes_and_duplicate_renames() {
    let mut s = Session::new();
    assert!(s.execute("layer.new", &json!({ "name": "A", "linetype": "NOPE" })).is_err());
    assert!(s.doc().unwrap().layer("A").is_none());
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    s.execute("layer.new", &json!({ "name": "B" })).unwrap();
    assert!(s.execute("layer.set", &json!({ "name": "A", "linetype": "ByLayer" })).is_err());
    assert!(s.execute("layer.set", &json!({ "name": "A", "newName": "b" })).is_err());
    assert_eq!(s.doc().unwrap().layers.iter().filter(|l| l.name.eq_ignore_ascii_case("b")).count(), 1);
    // A case-only rename of the same layer is fine.
    s.execute("layer.set", &json!({ "name": "A", "newName": "a", "linetype": "continuous" })).unwrap();
    assert_eq!(s.doc().unwrap().layer("a").unwrap().linetype, "Continuous");
}

#[test]
fn layer_cmdline_state_save_restore_rename_delete() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "L1", "color": "1" })).unwrap();
    // Test -LAYER A (stAte) Save
    s.script("-LAYER A S St1 \n\n").unwrap();
    assert!(s.doc().unwrap().layer_states.iter().any(|st| st.name == "St1"));

    // Modify layer L1 color
    s.execute("layer.set", &json!({ "name": "L1", "color": "2" })).unwrap();
    assert_eq!(s.doc().unwrap().layer("L1").unwrap().color, cadcraft_color::Color::Index(2));

    // Restore St1
    s.script("-LAYER A R St1 \n\n").unwrap();
    assert_eq!(s.doc().unwrap().layer("L1").unwrap().color, cadcraft_color::Color::Index(1));

    // Rename St1 -> St2 (Name)
    s.script("-LAYER A N St1 St2 \n\n").unwrap();
    assert!(s.doc().unwrap().layer_states.iter().any(|st| st.name == "St2"));
    assert!(!s.doc().unwrap().layer_states.iter().any(|st| st.name == "St1"));

    // Delete St2
    s.script("-LAYER A D St2 \n\n").unwrap();
    assert!(!s.doc().unwrap().layer_states.iter().any(|st| st.name == "St2"));
}

/// Space ends a layer name, so a name with a space in it is typed in double quotes, as in a script.
#[test]
fn a_quoted_layer_name_keeps_its_spaces_on_a_line_and_in_a_script() {
    fn session() -> Session {
        let mut s = Session::new();
        for name in ["Wall", "Wall Exit", "Door"] {
            s.execute("layer.new", &json!({ "name": name, "current": false })).unwrap();
        }
        s
    }
    let current = |s: &Session| s.doc().unwrap().header.str("CLAYER", "0");
    let frozen = |s: &Session| -> Vec<String> { s.doc().unwrap().layers.iter().filter(|l| l.frozen).map(|l| l.name.clone()).collect() };

    // Word by word, as the command line sends it: Space types a space only inside the quotes.
    let mut s = session();
    s.cmdline("-LAYER S").unwrap();
    assert!(!s.space_is_text("Wall"));
    assert!(s.space_is_text("\"Wall"));
    assert!(!s.space_is_text("\"Wall Exit\""));
    s.cmdline("\"Wall Exit\"").unwrap();
    assert_eq!(current(&s), "Wall Exit");
    assert!(s.running.is_some(), "the options are asked again");
    s.cancel();

    // What follows the closing quote is the next input; an unquoted word still ends at its space.
    for (line, layer, off) in [("-LAYER S \"Wall Exit\" F Wall ", "Wall Exit", "Wall"), ("-LAYER S Wall F \"Wall Exit\" ", "Wall", "Wall Exit")] {
        let mut s = session();
        s.cmdline(line).unwrap();
        assert_eq!((current(&s).as_str(), frozen(&s)), (layer, vec![off.to_string()]), "{line}: {:?}", s.log);
    }

    // Names of a list are quoted one by one.
    let mut s = session();
    s.script("-LAYER F \"Wall Exit\",Door\n\nLINE 0,0 1,0\n\n").unwrap();
    assert_eq!(frozen(&s), ["Wall Exit", "Door"], "{:?}", s.log);
    assert_eq!(s.doc().unwrap().model.len(), 1, "the script goes on: {:?}", s.log);

    // Every command that asks for a layer's name reads it so.
    let mut s = session();
    s.cmdline("SETVAR CLAYER \"Wall Exit\"").unwrap();
    assert_eq!(current(&s), "Wall Exit");
    let line = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
    s.execute("setvar", &json!({ "name": "CLAYER", "value": "0" })).unwrap();
    s.execute("select", &json!({ "handles": line["handles"] })).unwrap();
    s.cmdline("COPYTOLAYER").unwrap();
    s.cmdline("Name").unwrap();
    s.cmdline("\"Wall Exit\"").unwrap();
    // Enter at the base point: the copy stays in place.
    s.cmdline("").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| e.common.layer == "Wall Exit").count(), 2, "{:?}", s.log);

    // Quotes that hold no name are read as typed. They match nothing and use the prompt up, so the
    // blank after them does not take its default (every layer at PURGE, the current one at Color).
    // A space inside quotes that hold a comma or are not closed ends the input: the `*` after it is
    // no name to purge. Quotes with a space at an end stay together, so that no part of them
    // answers a prompt that is still open after refusing them (`A` for ` A `).
    for name in ["\"\"", "\"Wall,Door\"", "\"Wall", "\"Wall Exit,*,Door\"", "\"Wall\"Exit", "\"Wall \"", "\" * \"", "\" A \"", "\" Wall \""] {
        for line in [format!("-PURGE LA {name}  N"), format!("-LAYER C 1 {name} "), format!("SETVAR CLAYER {name} ")] {
            let mut s = session();
            let before = s.doc().unwrap().layers.clone();
            s.cmdline(&line).unwrap();
            s.cancel();
            assert!(s.doc().unwrap().layers == before && current(&s) == "0", "{line}: {:?}", s.log);
        }
    }

    // A quoted name with a space at an end acts on no layer state and no layer: the parts of it
    // do not answer a prompt that stays open (`St1` for ` St1 `, `Wall` for ` Wall `).
    let mut s = session();
    s.script("-LAYER A S St1 \n\n").unwrap();
    s.cmdline("-LAYER A D \" St1 \" ").unwrap();
    s.cancel();
    assert!(s.doc().unwrap().layer_states.iter().any(|st| st.name == "St1"), "{:?}", s.log);
    s.cmdline("SETVAR CLAYER \" Wall \" ").unwrap();
    s.cancel();
    assert_eq!(current(&s), "0", "{:?}", s.log);
}
