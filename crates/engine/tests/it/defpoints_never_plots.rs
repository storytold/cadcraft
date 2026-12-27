//! The layer Defpoints never plots. AutoCAD 2025 refuses to open a DXF whose Defpoints record
//! lacks group 290 = 0 (as reported in issue #4384), so no command, file or implicit layer
//! creation may leave that layer plottable.

use cadcraft_engine::Session;
use serde_json::json;

fn plots(s: &Session, layer: &str) -> bool {
    s.doc().unwrap().layer(layer).unwrap().plot
}

/// A drawing without the layer Defpoints, as a file written elsewhere can be.
fn without_defpoints() -> Session {
    let mut s = Session::new();
    s.doc_mut().unwrap().layers.retain(|l| !l.name.eq_ignore_ascii_case("Defpoints"));
    s
}

fn saved(s: &Session) -> String {
    String::from_utf8(cadcraft_io::write(s.doc().unwrap(), "a.dxf").unwrap()).unwrap()
}

/// Group 290 of the LAYER record `name`, `None` when the record has none.
fn plot_group(dxf: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect();
    let mut records = Vec::new();
    for (i, (code, value)) in pairs.iter().enumerate() {
        if *code == "0" && *value == "LAYER" {
            let end = pairs[i + 1..].iter().position(|(c, _)| *c == "0").map_or(pairs.len(), |n| i + 1 + n);
            records.push(&pairs[i + 1..end]);
        }
    }
    let record = records.iter().find(|r| r.iter().any(|(c, v)| *c == "2" && v.eq_ignore_ascii_case(name))).expect("the layer record");
    record.iter().find(|(c, _)| *c == "290").map(|(_, v)| (*v).to_string())
}

#[test]
fn layer_set_refuses_to_plot_defpoints_and_changes_nothing() {
    let mut s = Session::new();
    let before = s.doc().unwrap().layer("Defpoints").unwrap().clone();
    let undo = s.state().unwrap().undo.len();
    for name in ["Defpoints", "DEFPOINTS"] {
        let e = s.execute("layer.set", &json!({ "name": name, "plot": true, "color": 1 })).unwrap_err().to_string();
        assert!(e.contains("Defpoints cannot be plotted"), "{e}");
    }
    assert_eq!(s.doc().unwrap().layer("Defpoints").unwrap(), &before);
    assert_eq!(s.state().unwrap().undo.len(), undo, "no undo step for a refused call");
    // Turning plotting off, which it already is, stays allowed.
    s.execute("layer.set", &json!({ "name": "Defpoints", "plot": false, "color": 1 })).unwrap();
    assert!(!plots(&s, "Defpoints"));
    assert_eq!(plot_group(&saved(&s), "Defpoints").as_deref(), Some("0"));
}

#[test]
fn layer_new_defpoints_does_not_plot() {
    let mut s = without_defpoints();
    let e = s.execute("layer.new", &json!({ "name": "defpoints", "plot": true })).unwrap_err().to_string();
    assert!(e.contains("Defpoints cannot be plotted"), "{e}");
    assert!(s.doc().unwrap().layer("Defpoints").is_none());
    s.execute("layer.new", &json!({ "name": "DEFPOINTS" })).unwrap();
    assert!(!plots(&s, "Defpoints"));
}

#[test]
fn dash_layer_plot_refuses_defpoints_and_still_changes_the_others() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    s.execute("layer.set", &json!({ "name": "A", "plot": false })).unwrap();
    for line in ["-layer", "p", "p", "A,Defpoints", ""] {
        s.cmdline(line).unwrap();
    }
    assert!(plots(&s, "A"));
    assert!(!plots(&s, "Defpoints"));
    assert!(s.log.iter().any(|l| l.contains("Defpoints cannot be plotted")), "{:?}", s.log);
}

#[test]
fn a_defpoints_layer_made_for_an_object_does_not_plot() {
    // LAYMCH (as any caller of `ensure_layer`) and COPYTOLAYER make the missing layer.
    let mut s = without_defpoints();
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    s.execute("laymch", &json!({ "handles": [line], "layer": "Defpoints" })).unwrap();
    assert!(!plots(&s, "Defpoints"), "laymch");

    let mut s = without_defpoints();
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    // A new layer takes the current layer's settings, which plot.
    s.execute("copytolayer", &json!({ "handles": [line], "layer": "defpoints" })).unwrap();
    assert!(!plots(&s, "Defpoints"), "copytolayer");

    let mut s = without_defpoints();
    let d = s.doc_mut().unwrap();
    d.ensure_layer("Defpoints");
    assert!(!plots(&s, "Defpoints"), "ensure_layer");
}

#[test]
fn renaming_a_layer_to_defpoints_turns_its_plotting_off() {
    for (cmd, params) in
        [("layer.set", json!({ "name": "A", "newName": "DefPoints" })), ("rename", json!({ "table": "layer", "from": "A", "to": "DefPoints" }))]
    {
        let mut s = without_defpoints();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        s.execute(cmd, &params).unwrap();
        assert!(!plots(&s, "Defpoints"), "{cmd}");
        assert!(s.log.iter().any(|l| l.contains("plotting is now off")), "{cmd}: {:?}", s.log);
    }
    let mut s = without_defpoints();
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    let e = s.execute("layer.set", &json!({ "name": "A", "newName": "Defpoints", "plot": true })).unwrap_err().to_string();
    assert!(e.contains("Defpoints cannot be plotted"), "{e}");
    assert!(plots(&s, "A"), "a refused call changes nothing");
}

#[test]
fn a_plottable_defpoints_is_still_written_as_not_plotting() {
    // Whatever left the flag on, the file must not carry it.
    let mut s = Session::new();
    s.doc_mut().unwrap().layer_mut("Defpoints").unwrap().plot = true;
    assert_eq!(plot_group(&saved(&s), "Defpoints").as_deref(), Some("0"));
    // A plottable layer is written without the group, as before.
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    assert_eq!(plot_group(&saved(&s), "A"), None);
}

#[test]
fn a_file_whose_defpoints_plots_is_read_as_not_plotting() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    let dxf = saved(&s);
    // Drop Defpoints' group 290, as CADCraft 0.22.1 wrote it after `layer.set plot`. The line
    // ending is the writer's own, so the pair is matched by lines.
    let lines: Vec<&str> = dxf.lines().collect();
    let at = lines.iter().position(|l| l.trim() == "Defpoints").expect("the record's name");
    let flag = at + lines[at..].iter().position(|l| l.trim() == "290").expect("its 290");
    let damaged: Vec<&str> = lines.iter().enumerate().filter(|(i, _)| *i != flag && *i != flag + 1).map(|(_, l)| *l).collect();
    let d = cadcraft_io::read(damaged.join("\r\n").as_bytes(), "a.dxf").unwrap();
    assert!(!d.layer("Defpoints").unwrap().plot);
    assert!(d.layer("A").unwrap().plot);
    let resaved = String::from_utf8(cadcraft_io::write(&d, "b.dxf").unwrap()).unwrap();
    assert_eq!(plot_group(&resaved, "Defpoints").as_deref(), Some("0"));
}

#[test]
fn a_layer_state_from_a_file_does_not_make_defpoints_plot() {
    let mut s = Session::new();
    s.execute("layerstate.save", &json!({ "name": "base" })).unwrap();
    // A state that says Defpoints plots, in the drawing that is saved.
    for l in &mut s.doc_mut().unwrap().layer_states[0].layers {
        l.plot = true;
    }
    let d = cadcraft_io::read(saved(&s).as_bytes(), "a.dxf").unwrap();
    assert!(d.layer_states[0].layers.iter().any(|l| l.name == "Defpoints"), "the state holds the layer");
    *s.doc_mut().unwrap() = d;
    s.execute("layer.set", &json!({ "name": "0", "plot": false })).unwrap();
    s.execute("layerstate.restore", &json!({ "name": "base" })).unwrap();
    assert!(!plots(&s, "Defpoints"));
    assert!(plots(&s, "0"), "other layers take the state's flag");
}

#[test]
fn a_view_layer_snapshot_from_a_file_does_not_make_defpoints_plot() {
    // A view's layer snapshot is kept in CADCraft's own record, not with AutoCAD's layer states.
    let mut s = Session::new();
    s.doc_mut().unwrap().layer_mut("Defpoints").unwrap().plot = true;
    s.execute("view", &json!({ "option": "save", "name": "V", "layerSnapshot": true })).unwrap();
    let d = cadcraft_io::read(saved(&s).as_bytes(), "a.dxf").unwrap();
    assert!(d.layer_states.iter().any(|st| st.layers.iter().any(|l| l.name == "Defpoints")), "the snapshot holds the layer");
    *s.doc_mut().unwrap() = d;
    s.execute("view", &json!({ "option": "restore", "name": "V" })).unwrap();
    assert!(!plots(&s, "Defpoints"));
}

#[test]
fn a_refused_layer_new_records_no_undo_step_and_keeps_redo() {
    let mut s = without_defpoints();
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    s.execute("layer.new", &json!({ "name": "B" })).unwrap();
    s.execute("u", &json!({})).unwrap();
    let steps = |s: &Session| {
        let st = s.state().unwrap();
        (st.undo.len(), st.redo.len())
    };
    let before = steps(&s);
    assert!(before.1 > 0, "something to redo");
    for params in [json!({ "name": "Defpoints", "plot": true }), json!({ "name": "A" }), json!({ "name": "C", "linetype": "NotLoaded" })] {
        assert!(s.execute("layer.new", &params).is_err(), "{params}");
        assert_eq!(steps(&s), before, "{params}");
    }
    s.execute("redo", &json!({})).unwrap();
    assert!(s.doc().unwrap().layer("B").is_some());
}

/// `dxf` with the header variable `name` holding `value`, as a file can bring one.
fn with_header(dxf: &str, name: &str, value: &str) -> String {
    let variable = format!("${name}");
    let mut lines: Vec<&str> = dxf.lines().collect();
    // The first ENDSEC closes the header; its group code is the line before it.
    let at = lines.iter().position(|l| l.trim() == "ENDSEC").expect("the header's end") - 1;
    lines.splice(at..at, ["9", &variable, "1", value]);
    lines.join("\r\n")
}

#[test]
fn a_stored_layer_table_from_a_file_does_not_make_defpoints_plot() {
    // LAYERP puts back a table kept in a header variable; LAYUNISO only turns on the layers in its own.
    for (variable, cmd) in [("CADCRAFT_LAYERP", "layerp"), ("CADCRAFT_LAYISO", "layuniso")] {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "A" })).unwrap();
        let mut stored = s.doc().unwrap().layers.to_vec();
        // The stored copy says Defpoints plots and A does not.
        for l in &mut stored {
            l.plot = l.name != "A";
        }
        let dxf = with_header(&saved(&s), variable, &serde_json::to_string(&stored).unwrap());
        *s.doc_mut().unwrap() = cadcraft_io::read(dxf.as_bytes(), "a.dxf").unwrap();
        s.execute(cmd, &json!({})).unwrap();
        assert!(!plots(&s, "Defpoints"), "{cmd}");
        assert_eq!(plots(&s, "A"), cmd == "layuniso", "{cmd}: only LAYERP puts the stored settings back");
        assert!(plots(&s, "0"), "{cmd}");
    }
}

#[test]
fn restoring_a_layer_state_or_view_snapshot_holds_defpoints_to_the_rule() {
    // Reading a drawing clears the flag in saved tables; restoring one must not rely on that.
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    s.execute("layerstate.save", &json!({ "name": "base" })).unwrap();
    s.execute("view", &json!({ "option": "save", "name": "V", "layerSnapshot": true })).unwrap();
    // The stored tables say Defpoints plots and A does not.
    for state in &mut s.doc_mut().unwrap().layer_states {
        for l in &mut state.layers {
            l.plot = l.name != "A";
        }
    }
    for (cmd, params) in [("layerstate.restore", json!({ "name": "base" })), ("view", json!({ "option": "restore", "name": "V" }))] {
        s.execute("layer.set", &json!({ "name": "A", "plot": true })).unwrap();
        s.execute(cmd, &params).unwrap();
        assert!(!plots(&s, "Defpoints"), "{cmd}");
        assert!(!plots(&s, "A"), "{cmd}: the stored table was put back");
    }
}

#[test]
fn an_svg_layer_named_defpoints_does_not_plot() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="10mm" height="10mm" viewBox="0 0 10 10"><g inkscape:groupmode="layer" inkscape:label="defpoints"><line x1="0" y1="0" x2="5" y2="5" stroke="black"/></g></svg>"##;
    let d = cadcraft_io::read(svg.as_bytes(), "a.svg").unwrap();
    let found: Vec<_> = d.layers.iter().filter(|l| l.name.eq_ignore_ascii_case("Defpoints")).collect();
    assert_eq!(found.len(), 1, "one record for the name: {found:?}");
    assert!(!found[0].plot);
    assert_eq!(d.model.len(), 1, "the line is read");
}
