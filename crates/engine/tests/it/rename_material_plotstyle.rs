//! RENAME and -RENAME for materials and plot styles.
//!
//! Materials are kept from the file without being modelled (the `ACAD_MATERIAL` dictionary and
//! its MATERIAL objects); objects name a material by handle, so a rename changes the dictionary
//! key and the material's own name. A plot style of a drawing of named plot styles is only a name
//! that layers, objects, saved layer states and CPLOTSTYLE hold.
//!
//! What is refused follows Autodesk's public help: standard items can't be renamed ("You can't
//! rename some standard items", Rename dialog, help.autodesk.com GUID-D6330A0F), nor the NORMAL
//! plot style or plot styles in a colour-dependent table (GUID-79BA202E). The messages for those
//! are the siblings' (layer 0, linetypes ByLayer/ByBlock), not measured for these types.

use cadcraft_engine::Session;
use std::sync::Arc;

use cadcraft_engine::doc::foreign::{Foreign, ForeignObject};
use cadcraft_engine::doc::{Drawing, EntityKind, Handle, LayerState, RawTag};
use serde_json::json;

/// DXF groups as (code, value), from text with one group per two lines.
fn groups(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].trim().to_string(), c[1].to_string())).collect()
}

fn text(groups: &[(String, String)]) -> String {
    groups.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

fn at(groups: &[(String, String)], from: usize, code: &str, value: &str) -> usize {
    from + groups[from..].iter().position(|(c, v)| c == code && v == value).unwrap()
}

/// A file with materials, laid out as the public DXF Reference's MATERIAL page describes (owned
/// by the named object dictionary's `ACAD_MATERIAL` dictionary, group 1 the name): a MATERIAL
/// class, that dictionary holding the three names `rename` treats as standard and Steel and
/// Glass, and a line whose material (group 347) is Steel. Made from a DXF CADCraft writes, so the
/// rest of the file is what CADCraft reads.
fn with_materials() -> Session {
    with_materials_named(&[("ByBlock", "FFA1"), ("ByLayer", "FFA2"), ("Global", "FFA3"), ("Steel", "FFA4"), ("Glass", "FFA5")])
}

/// [`with_materials`] with the materials `names` (name, handle); the line's material is FFA4.
fn with_materials_named(names: &[(&str, &str)]) -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    let mut g = groups(&cadcraft_io::write_dxf(s.doc().unwrap()));
    let g2 = |c: &str, v: &str| (c.to_string(), v.to_string());
    // The class, first in CLASSES.
    let classes = at(&g, 0, "2", "CLASSES") + 1;
    let class = [
        g2("0", "CLASS"),
        g2("1", "MATERIAL"),
        g2("2", "AcDbMaterial"),
        g2("3", "ObjectDBX Classes"),
        g2("90", "1153"),
        g2("280", "0"),
        g2("281", "0"),
    ];
    g.splice(classes..classes, class);
    // The line's material.
    let line = at(&g, 0, "0", "LINE");
    let layer = at(&g, line, "8", "0") + 1;
    g.insert(layer, g2("347", "FFA4"));
    // The dictionary entry, in the named object dictionary (the first object).
    let objects = at(&g, 0, "2", "OBJECTS");
    let nod = at(&g, objects, "0", "DICTIONARY");
    let nod_handle = g[nod + 1].1.clone();
    let entry = at(&g, nod, "100", "AcDbDictionary") + 1;
    g.splice(entry..entry, [g2("3", "ACAD_MATERIAL"), g2("350", "FFA0")]);
    let mut objs = vec![g2("0", "DICTIONARY"), g2("5", "FFA0"), g2("330", &nod_handle), g2("100", "AcDbDictionary"), g2("281", "1")];
    for (n, h) in names {
        objs.extend([g2("3", n), g2("350", h)]);
    }
    for &(n, h) in names {
        objs.extend([
            g2("0", "MATERIAL"),
            g2("5", h),
            g2("102", "{ACAD_REACTORS"),
            g2("330", "FFA0"),
            g2("102", "}"),
            g2("330", "FFA0"),
            g2("100", "AcDbMaterial"),
            g2("1", n),
            g2("2", &format!("{n} description")),
        ]);
    }
    let end = at(&g, objects, "0", "ENDSEC");
    g.splice(end..end, objs);
    let d = cadcraft_io::read_dxf(text(&g).as_bytes()).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "materials", None);
    s
}

fn material_names(d: &Drawing) -> Vec<String> {
    d.foreign.materials().into_iter().map(|(n, _)| n).collect()
}

/// The name (group 1) of the MATERIAL the line names (its group 347).
fn line_material(d: &Drawing) -> String {
    let line = d.model.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap();
    let h = d.foreign.entities.get(&line.handle).and_then(|x| x.props.iter().find(|t| t.code == 347)).unwrap();
    let h = Handle::parse_hex(h.value.trim()).unwrap();
    let m = d.foreign.objects.iter().find(|o| o.handle == h && o.kind == "MATERIAL").unwrap();
    m.tags.iter().find(|t| t.code == 1).unwrap().value.clone()
}

fn said(s: &mut Session, script: &str) -> Vec<String> {
    let n = s.log.len();
    s.script(script).unwrap();
    assert!(s.running.is_none(), "{script}: {}", s.prompt_text());
    s.log[n..].to_vec()
}

fn says(log: &[String], text: &str) -> bool {
    log.iter().any(|l| l.contains(text))
}

#[test]
fn a_material_renames_in_its_dictionary_and_object_and_survives_a_save() {
    let mut s = with_materials();
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Steel", "Glass"]);
    assert_eq!(line_material(s.doc().unwrap()), "Steel");
    let undo = s.state().unwrap().undo.len();
    said(&mut s, "-RENAME M steel Iron\n");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "one undo step");
    let d = s.doc().unwrap();
    assert_eq!(material_names(d), ["ByBlock", "ByLayer", "Global", "Iron", "Glass"]);
    assert_eq!(line_material(d), "Iron", "the line still names the renamed material");
    // DXF: the renamed dictionary key and MATERIAL name are written; the line still points at it.
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    assert_eq!(material_names(&back), ["ByBlock", "ByLayer", "Global", "Iron", "Glass"]);
    assert_eq!(line_material(&back), "Iron");
    // UNDO takes the whole rename back.
    s.undo().unwrap();
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Steel", "Glass"]);
    assert_eq!(line_material(s.doc().unwrap()), "Steel");
}

#[test]
fn a_dwg_save_drops_materials_whether_renamed_or_not() {
    // The DWG writer drops other programs' class objects, MATERIAL among them (gaps FF1), on main
    // as well: a renamed material fares as an unrenamed one, and nothing fails.
    cadcraft_io::dwg_worker::allow_in_process();
    let through_dwg = |s: &Session| {
        let bytes = cadcraft_io::write(s.doc().unwrap(), "materials.dwg").unwrap();
        material_names(&cadcraft_io::read(&bytes, "materials.dwg").unwrap())
    };
    let mut s = with_materials();
    let plain = through_dwg(&s);
    // Today the DWG keeps none (so this checks only that a rename doesn't make a DWG save fail);
    // once it keeps materials this fails here, and the comparison below then checks the names.
    assert!(plain.is_empty(), "{plain:?}");
    said(&mut s, "-RENAME M Steel Iron\n");
    let renamed: Vec<String> = plain.iter().map(|n| if n == "Steel" { "Iron".to_string() } else { n.clone() }).collect();
    assert_eq!(through_dwg(&s), renamed);
}

#[test]
fn material_names_it_cannot_take_end_the_command() {
    let mut s = with_materials();
    let lines = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
    for (script, message) in [
        ("-RENAME M NOSUCH\n", "Cannot find material \"NOSUCH\"."),
        ("-RENAME M Global\n", "Cannot rename material \"Global\"."),
        ("-RENAME M bylayer\n", "Invalid material name."),
        ("-RENAME M ByBlock\n", "Invalid material name."),
        ("-RENAME M Steel A<B\n", "Invalid material name."),
        ("-RENAME M Steel X|Y\n", "Invalid material name."),
        ("-RENAME M Steel ByLayer\n", "Invalid material name."),
        ("-RENAME M Steel glass\n", "A material named \"glass\" already exists."),
        ("-RENAME M Steel GLOBAL\n", "A material named \"GLOBAL\" already exists."),
    ] {
        let n = lines(&s);
        let log = said(&mut s, &format!("{script}LINE 0,0 4,0\n\n"));
        assert!(says(&log, message), "{script}: {log:?}");
        assert_eq!(says(&log, "*Invalid*"), message.starts_with("Cannot rename") || message.ends_with("already exists."), "{script}: {log:?}");
        assert_eq!(lines(&s), n + 1, "{script}: the next input starts a command");
    }
    // No new name at all is an invalid one; Esc leaves the materials as they were.
    s.cmdline("-RENAME M Steel").unwrap();
    let n = s.log.len();
    s.cmdline("").unwrap();
    assert!(s.running.is_none() && says(&s.log[n..], "Invalid material name."), "{:?}", &s.log[n..]);
    s.cmdline("-RENAME M Steel").unwrap();
    s.cancel();
    assert!(s.running.is_none());
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Steel", "Glass"]);
    // Another case of its own name is a rename; the same name changes nothing and adds no step.
    said(&mut s, "-RENAME M steel STEEL\n");
    assert_eq!(material_names(s.doc().unwrap())[3], "STEEL");
    let undo = s.state().unwrap().undo.len();
    said(&mut s, "-RENAME M STEEL STEEL\n");
    assert_eq!(s.state().unwrap().undo.len(), undo);
    // A drawing without materials has none to find.
    let mut empty = Session::new();
    assert!(says(&said(&mut empty, "-RENAME M Steel\n"), "Cannot find material \"Steel\"."));
}

#[test]
fn json_material_rename_refuses_as_the_prompts_do() {
    let mut s = with_materials();
    let undo = s.state().unwrap().undo.len();
    s.execute("rename", &json!({ "table": "material", "from": "glass", "to": " Clear " })).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    assert_eq!(material_names(s.doc().unwrap())[4], "Clear");
    for (from, to) in [
        ("Global", "World"),
        ("ByLayer", "X"),
        ("byblock", "X"),
        ("Nope", "X"),
        ("Clear", "steel"),
        ("Clear", "Global"),
        ("Clear", "ByBlock"),
        ("Clear", "a*b"),
        ("Clear", ""),
    ] {
        assert!(s.execute("rename", &json!({ "table": "material", "from": from, "to": to })).is_err(), "{from} to {to}");
    }
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Steel", "Clear"]);
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "a refused rename records no step");
    let err =
        |s: &mut Session, from: &str, to: &str| s.execute("rename", &json!({ "table": "material", "from": from, "to": to })).unwrap_err().to_string();
    assert!(err(&mut s, "Clear", "bylayer").contains("invalid material name"));
    assert!(err(&mut s, "Clear", "Steel").contains("already exists"));
    // Renaming to its own name changes nothing and records no step.
    s.execute("rename", &json!({ "table": "material", "from": "clear", "to": "Clear" })).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    // Global is taken even in a file that lacks it.
    let mut lacking = with_materials_named(&[("Steel", "FFA4"), ("Glass", "FFA5")]);
    assert_eq!(material_names(lacking.doc().unwrap()), ["Steel", "Glass"]);
    assert!(err(&mut lacking, "Steel", "global").contains("already exists"));
    assert!(says(&said(&mut lacking, "-RENAME M Steel GLOBAL\n"), "A material named \"GLOBAL\" already exists."));
    said(&mut lacking, "-RENAME M Glass Clear\n");
    assert_eq!(material_names(lacking.doc().unwrap()), ["Steel", "Clear"]);
}

/// A drawing whose kept data is an `ACAD_MATERIAL` dictionary naming Steel (a MATERIAL object)
/// and Glass, whose handle no kept object has.
fn with_kept_materials() -> Session {
    let tag = |code: i32, value: &str| RawTag { code, value: value.to_string() };
    let dict = ForeignObject {
        handle: Handle(0x20),
        kind: "DICTIONARY".into(),
        tags: vec![tag(100, "AcDbDictionary"), tag(3, "Steel"), tag(350, "21"), tag(3, "Glass"), tag(350, "22")],
    };
    let steel = ForeignObject {
        handle: Handle(0x21),
        kind: "MATERIAL".into(),
        tags: vec![tag(330, "20"), tag(100, "AcDbMaterial"), tag(1, "Steel"), tag(2, "Steel description")],
    };
    let foreign = Foreign { objects: vec![dict, steel], dictionary: vec![("ACAD_MATERIAL".into(), Handle(0x20))], ..Foreign::default() };
    let d = Drawing { foreign: Arc::new(foreign), ..Drawing::default() };
    let mut s = Session::empty();
    s.open_drawing(d, "kept materials", None);
    s
}

#[test]
fn a_material_whose_object_is_missing_is_refused_without_a_change_or_step() {
    let mut s = with_kept_materials();
    let undo = s.state().unwrap().undo.len();
    let before = s.doc().unwrap().foreign.clone();
    assert!(s.execute("rename", &json!({ "table": "material", "from": "Glass", "to": "Clear" })).is_err());
    // At the prompts too; Esc then leaves the command.
    let n = s.log.len();
    let typed = s.cmdline("-RENAME M Glass Clear");
    let refused =
        typed.as_ref().err().map(ToString::to_string).into_iter().chain(s.log[n..].iter().cloned()).any(|l| l.contains("cannot be renamed"));
    assert!(refused, "{typed:?} {:?}", &s.log[n..]);
    s.cancel();
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().foreign, before, "neither the dictionary key nor any name changed");
    assert_eq!(s.state().unwrap().undo.len(), undo, "a refused rename records no step");
    // The material that has its object renames, in one step.
    s.execute("rename", &json!({ "table": "material", "from": "steel", "to": "Iron" })).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    assert_eq!(material_names(s.doc().unwrap()), ["Iron", "Glass"]);
    let name = s.doc().unwrap().foreign.objects[1].tags.iter().find(|t| t.code == 1).unwrap().value.clone();
    assert_eq!(name, "Iron");
}

/// A drawing of named plot styles: layer Walls plots with Pen1, a line on it with Pen1, a circle
/// with Pen2, a block definition's line with Pen1, a saved layer state's Walls with Pen1 and
/// CPLOTSTYLE Pen1.
fn with_plot_styles() -> Session {
    let mut s = Session::new();
    s.doc_mut().unwrap().header.set_i64("PSTYLEMODE", 0);
    s.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
    s.execute("layer.set", &json!({ "name": "Walls", "plotStyle": "Pen1" })).unwrap();
    let h = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    s.execute("plotstyle", &json!({ "name": "Pen1", "handle": h })).unwrap();
    let c = s.execute("circle", &json!({ "center": [5, 5], "radius": 1 })).unwrap()["handle"].as_str().unwrap().to_string();
    s.execute("plotstyle", &json!({ "name": "Pen2", "handle": c })).unwrap();
    let b = s.execute("line", &json!({ "points": [[0, 2], [1, 2]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    s.execute("plotstyle", &json!({ "name": "pen1", "handle": b })).unwrap();
    s.execute("block", &json!({ "name": "Blk", "base": [0, 0], "handles": [b], "keep": "delete" })).unwrap();
    let mut walls = s.doc().unwrap().layer("Walls").unwrap().clone();
    walls.plot_style = "Pen1".into();
    s.doc_mut().unwrap().layer_states.push(LayerState { name: "St".into(), layers: vec![walls], ..LayerState::default() });
    s.execute("plotstyle", &json!({ "name": "Pen1" })).unwrap();
    s
}

/// Every plot style name the drawing holds, where it holds it.
fn plot_styles(d: &Drawing) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    v.push(format!("layer {}", d.layer("Walls").unwrap().plot_style));
    for e in d.model.iter() {
        v.push(format!("model {}", e.common.plot_style));
    }
    for e in d.block("Blk").unwrap().entities.iter() {
        v.push(format!("block {}", e.common.plot_style));
    }
    v.push(format!("state {}", d.layer_states[0].layers[0].plot_style));
    v.push(format!("current {}", d.header.str("CPLOTSTYLE", "")));
    v
}

#[test]
fn a_plot_style_renames_everywhere_the_drawing_names_it() {
    let mut s = with_plot_styles();
    let before = ["layer Pen1", "model Pen1", "model Pen2", "block pen1", "state Pen1", "current Pen1"];
    assert_eq!(plot_styles(s.doc().unwrap()), before);
    s.cmdline("-RENAME P").unwrap();
    assert!(s.prompt_text().contains("Enter old plot style name"), "{}", s.prompt_text());
    s.cancel();
    let undo = s.state().unwrap().undo.len();
    said(&mut s, "-RENAME P PEN1 Ink\n");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "one undo step");
    assert_eq!(plot_styles(s.doc().unwrap()), ["layer Ink", "model Ink", "model Pen2", "block Ink", "state Ink", "current Ink"]);
    // DXF keeps the renamed names (the plot style dictionary is written from them).
    // CPLOTSTYLE is not written to DXF (on main before this change too), so it is left out here.
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let mut got: Vec<String> = plot_styles(&back).into_iter().filter(|p| !p.starts_with("current")).collect();
    got.sort();
    assert_eq!(got, ["block Ink", "layer Ink", "model Ink", "model Pen2", "state Ink"]);
    s.undo().unwrap();
    assert_eq!(plot_styles(s.doc().unwrap()), before);
}

#[test]
fn a_renamed_plot_style_survives_a_dwg_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = with_plot_styles();
    said(&mut s, "-RENAME P Pen2 Thin\n");
    let bytes = cadcraft_io::write(s.doc().unwrap(), "styles.dwg").unwrap();
    let back = cadcraft_io::read(&bytes, "styles.dwg").unwrap();
    let styles: Vec<&str> = back.model.iter().map(|e| e.common.plot_style.as_str()).collect();
    assert!(styles.contains(&"Thin") && !styles.contains(&"Pen2"), "{styles:?}");
    assert_eq!(back.layer("Walls").unwrap().plot_style, "Pen1");
}

/// A drawing of named plot styles holding an object CADCraft doesn't model (`ACME_WIDGET`, handle
/// FFB0) that names plot style Pen1 by its dictionary entry's handle (group 390), as read from a file.
fn with_kept_widget() -> Session {
    let s = with_plot_styles();
    let mut g = groups(&cadcraft_io::write_dxf(s.doc().unwrap()));
    let g2 = |c: &str, v: &str| (c.to_string(), v.to_string());
    let classes = at(&g, 0, "2", "CLASSES") + 1;
    let class = [g2("0", "CLASS"), g2("1", "ACME_WIDGET"), g2("2", "AcmeWidget"), g2("3", "ACME"), g2("90", "0"), g2("280", "0"), g2("281", "1")];
    g.splice(classes..classes, class);
    // Model space's line (the block's comes first, in BLOCKS).
    let line = at(&g, at(&g, 0, "2", "ENTITIES"), "0", "LINE");
    assert_eq!(g[line + 2].0, "330");
    let owner = g[line + 2].1.clone();
    let pen1 = g[line..].iter().find(|(c, _)| c == "390").unwrap().1.clone();
    let widget = [
        g2("0", "ACME_WIDGET"),
        g2("5", "FFB0"),
        g2("330", &owner),
        g2("100", "AcDbEntity"),
        g2("8", "0"),
        g2("390", &pen1),
        g2("100", "AcmeWidget"),
        g2("10", "1.0"),
        g2("20", "2.0"),
        g2("30", "0.0"),
    ];
    let next = line + 1 + g[line + 1..].iter().position(|(c, _)| c == "0").unwrap();
    g.splice(next..next, widget);
    let mut d = cadcraft_io::read_dxf(text(&g).as_bytes()).unwrap();
    d.header.set_i64("PSTYLEMODE", 0);
    let mut s2 = Session::empty();
    s2.open_drawing(d, "widget", None);
    s2
}

fn widget_style(d: &Drawing) -> Option<String> {
    d.model.iter().find(|e| matches!(e.kind, EntityKind::Unknown(_))).map(|e| e.common.plot_style.clone())
}

#[test]
fn an_object_kept_as_read_keeps_its_renamed_plot_style() {
    // An object CADCraft doesn't model is written from the groups it was read with: its 390 names
    // the plot style's dictionary entry by handle, which saving maps to the entry of that name.
    let mut s2 = with_kept_widget();
    assert_eq!(widget_style(s2.doc().unwrap()).as_deref(), Some("Pen1"));
    said(&mut s2, "-RENAME P Pen1 Ink\n");
    assert_eq!(widget_style(s2.doc().unwrap()).as_deref(), Some("Ink"));
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s2.doc().unwrap()).as_bytes()).unwrap();
    assert_eq!(widget_style(&back).as_deref(), Some("Ink"), "saved with the renamed entry");
}

#[test]
fn plot_style_names_it_cannot_take_end_the_command() {
    let mut s = with_plot_styles();
    let before = plot_styles(s.doc().unwrap());
    let lines = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
    for (script, message) in [
        ("-RENAME P NOSUCH\n", "Cannot find plot style \"NOSUCH\"."),
        ("-RENAME P normal\n", "Cannot rename plot style \"normal\"."),
        ("-RENAME P ByLayer\n", "Invalid plot style name."),
        ("-RENAME P byblock\n", "Invalid plot style name."),
        ("-RENAME P Pen1 A<B\n", "Invalid plot style name."),
        ("-RENAME P Pen1 X|Y\n", "Invalid plot style name."),
        ("-RENAME P Pen1 BYLAYER\n", "Invalid plot style name."),
        ("-RENAME P Pen1 pen2\n", "A plot style named \"pen2\" already exists."),
        ("-RENAME P Pen1 NORMAL\n", "A plot style named \"NORMAL\" already exists."),
    ] {
        let n = lines(&s);
        let log = said(&mut s, &format!("{script}LINE 0,0 4,0\n\n"));
        assert!(says(&log, message), "{script}: {log:?}");
        assert_eq!(says(&log, "*Invalid*"), message.starts_with("Cannot rename") || message.ends_with("already exists."), "{script}: {log:?}");
        assert_eq!(lines(&s), n + 1, "{script}: the next input starts a command");
    }
    assert_eq!(plot_styles(s.doc().unwrap()).len(), before.len() + 9, "only the lines drawn were added");
    // No new name; Esc.
    s.cmdline("-RENAME P Pen1").unwrap();
    let n = s.log.len();
    s.cmdline("").unwrap();
    assert!(s.running.is_none() && says(&s.log[n..], "Invalid plot style name."), "{:?}", &s.log[n..]);
    s.cmdline("-RENAME P Pen1").unwrap();
    s.cancel();
    assert_eq!(s.doc().unwrap().layer("Walls").unwrap().plot_style, "Pen1");
    // A drawing of colour-dependent plot styles (the default) has none to rename.
    let mut ctb = with_plot_styles();
    ctb.doc_mut().unwrap().header.set_i64("PSTYLEMODE", 1);
    let log = said(&mut ctb, "-RENAME P Pen1\nLINE 0,0 4,0\n\n");
    assert!(says(&log, "This drawing uses colour-dependent plot styles, which cannot be renamed."), "{log:?}");
    assert_eq!(ctb.doc().unwrap().layer("Walls").unwrap().plot_style, "Pen1");
    assert!(ctb.execute("rename", &json!({ "table": "plotstyle", "from": "Pen1", "to": "Ink" })).is_err());
}

#[test]
fn json_plot_style_rename_refuses_as_the_prompts_do() {
    let mut s = with_plot_styles();
    let undo = s.state().unwrap().undo.len();
    s.execute("rename", &json!({ "table": "plotstyle", "from": "pen2", "to": " Thin " })).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    assert!(plot_styles(s.doc().unwrap()).contains(&"model Thin".to_string()));
    for (from, to) in
        [("Normal", "X"), ("ByLayer", "X"), ("Nope", "X"), ("Thin", "pen1"), ("Thin", "normal"), ("Thin", "ByBlock"), ("Thin", "a*b"), ("Thin", "")]
    {
        assert!(s.execute("rename", &json!({ "table": "plotstyle", "from": from, "to": to })).is_err(), "{from} to {to}");
    }
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "a refused rename records no step");
    // Renaming to its own name changes nothing and records no step.
    s.execute("rename", &json!({ "table": "plotstyle", "from": "thin", "to": "Thin" })).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    // A name only a saved layer state, or only a block definition, holds is one of the drawing's.
    s.doc_mut().unwrap().layer_states[0].layers[0].plot_style = "Archived".into();
    s.execute("rename", &json!({ "table": "plotstyle", "from": "archived", "to": "Kept" })).unwrap();
    assert_eq!(s.doc().unwrap().layer_states[0].layers[0].plot_style, "Kept");
    s.execute("plotstyle", &json!({ "name": "ByLayer" })).unwrap();
    s.execute("layer.set", &json!({ "name": "Walls", "plotStyle": "Normal" })).unwrap();
    for e in s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect::<Vec<_>>() {
        s.execute("plotstyle", &json!({ "name": "Normal", "handle": e })).unwrap();
    }
    s.doc_mut().unwrap().layer_states.clear();
    // Only the block's line names Pen1 now.
    said(&mut s, "-RENAME P Pen1 InBlock\n");
    assert_eq!(s.doc().unwrap().block("Blk").unwrap().entities.iter().next().unwrap().common.plot_style, "InBlock");
    // A name CPLOTSTYLE alone holds is one of the drawing's.
    s.execute("plotstyle", &json!({ "name": "Lonely" })).unwrap();
    s.execute("rename", &json!({ "table": "plotstyle", "from": "lonely", "to": "Single" })).unwrap();
    assert_eq!(s.doc().unwrap().header.str("CPLOTSTYLE", ""), "Single");
}

#[test]
fn a_drawing_of_many_by_layer_objects_refuses_a_taken_name_and_renames_to_a_free_one() {
    // Nearly every object plots ByLayer: the layer Walls names Pen1, and only the object after
    // the 5,000 ByLayer ones names Ink, so finding Ink walks past them.
    let mut s = Session::new();
    s.doc_mut().unwrap().header.set_i64("PSTYLEMODE", 0);
    s.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
    s.execute("layer.set", &json!({ "name": "Walls", "plotStyle": "Pen1" })).unwrap();
    let line = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap()["handles"][0].as_str().unwrap().to_string();
    let d = s.doc_mut().unwrap();
    let proto = d.model.iter().find(|e| e.handle.hex() == line).unwrap().as_ref().clone();
    assert_eq!(proto.common.plot_style, "ByLayer");
    for _ in 0..5000 {
        let mut e = proto.clone();
        e.handle = d.new_handle();
        d.model.push(e);
    }
    let mut last = proto.clone();
    last.handle = d.new_handle();
    last.common.plot_style = "Ink".into();
    d.model.push(last);
    // An object with no plot style name (a damaged file): an empty value is not a name.
    let mut blank = proto.clone();
    blank.handle = d.new_handle();
    blank.common.plot_style = String::new();
    d.model.push(blank);
    let undo = s.state().unwrap().undo.len();
    let err = s.execute("rename", &json!({ "table": "plotstyle", "from": "", "to": "Named" })).unwrap_err().to_string();
    assert!(err.contains("no plot style"), "{err}");
    assert!(says(&said(&mut s, "-RENAME P pen1 INK\n"), "A plot style named \"INK\" already exists."));
    let err = s.execute("rename", &json!({ "table": "plotstyle", "from": "Pen1", "to": "ink" })).unwrap_err().to_string();
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(s.state().unwrap().undo.len(), undo, "a refused rename records no step");
    // The layer's spelling, found first, is the stored one: renaming to an object's other
    // spelling of the same name is a rename, and gives every holder that spelling.
    let mut shout = proto.clone();
    shout.handle = s.doc_mut().unwrap().new_handle();
    shout.common.plot_style = "PEN1".into();
    s.doc_mut().unwrap().model.push(shout);
    let undo = s.state().unwrap().undo.len();
    said(&mut s, "-RENAME P pen1 PEN1\n");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    assert_eq!(s.doc().unwrap().layer("Walls").unwrap().plot_style, "PEN1");
    said(&mut s, "-RENAME P pen1 Free\n");
    assert_eq!(s.state().unwrap().undo.len(), undo + 2, "one undo step");
    let d = s.doc().unwrap();
    assert_eq!(d.layer("Walls").unwrap().plot_style, "Free");
    let styles: Vec<&str> = d.model.iter().map(|e| e.common.plot_style.as_str()).filter(|p| *p != "ByLayer").collect();
    assert_eq!(styles, ["Ink", "", "Free"]);
}

#[test]
fn a_new_name_holding_a_line_break_or_other_control_character_is_refused() {
    // Saving to DXF writes a line break in a name as a space, so the saved name would not be the
    // one given.
    let mut s = with_materials();
    let undo = s.state().unwrap().undo.len();
    for to in ["Gl\nass", "Iron\r\nCast", "Iron\tCast"] {
        let err = s.execute("rename", &json!({ "table": "material", "from": "Steel", "to": to })).unwrap_err().to_string();
        assert!(err.contains("invalid material name"), "{to:?}: {err}");
    }
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Steel", "Glass"]);
    assert_eq!(s.state().unwrap().undo.len(), undo, "a refused rename records no step");
    let mut p = with_plot_styles();
    let before = plot_styles(p.doc().unwrap());
    let undo = p.state().unwrap().undo.len();
    for to in ["Pen\n2", "Pen\r\nTwo", "Pen\tTwo"] {
        let err = p.execute("rename", &json!({ "table": "plotstyle", "from": "Pen1", "to": to })).unwrap_err().to_string();
        assert!(err.contains("invalid plot style name"), "{to:?}: {err}");
    }
    assert_eq!(plot_styles(p.doc().unwrap()), before);
    assert_eq!(p.state().unwrap().undo.len(), undo, "a refused rename records no step");
}

/// A block `Blk` made from the drawing's line, and the handle of a reference to it.
fn with_block_reference(s: &mut Session) -> Handle {
    let line = s.execute("entities", &json!({ "type": "LINE" })).unwrap()["entities"][0]["handle"].as_str().unwrap().to_string();
    s.execute("block", &json!({ "name": "Blk", "base": [0, 0], "handles": [line], "keep": "convert" })).unwrap();
    let ins = s.execute("entities", &json!({ "type": "INSERT" })).unwrap()["entities"][0]["handle"].as_str().unwrap().to_string();
    Handle::parse_hex(&ins).unwrap()
}

/// Both drawing-wide renames this change adds, as (table, from, to) for the drawing it is run on.
fn renames_refused(s: &mut Session, table: &str, from: &str, to: &str, why: &str) {
    let undo = s.state().unwrap().undo.len();
    let foreign = s.doc().unwrap().foreign.clone();
    let layer = s.doc().unwrap().layers.iter().map(|l| l.plot_style.clone()).collect::<Vec<_>>();
    let err = s.execute("rename", &json!({ "table": table, "from": from, "to": to })).unwrap_err().to_string();
    assert!(err.contains(why), "{table}: {err}");
    // At the prompts the command ends at the old-name prompt on the same message (an `Ok` step, not the
    // error `run_rename` would return later).
    let n = s.log.len();
    let typed = s.cmdline(&format!("-RENAME {} {from} {to}", if table == "material" { "M" } else { "P" }));
    assert!(typed.is_ok() && says(&s.log[n..], why), "{table}: {typed:?} {:?}", &s.log[n..]);
    s.cancel();
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().foreign, foreign, "{table}: nothing kept changed");
    assert_eq!(s.doc().unwrap().layers.iter().map(|l| l.plot_style.clone()).collect::<Vec<_>>(), layer, "{table}: no layer changed");
    assert_eq!(s.state().unwrap().undo.len(), undo, "{table}: a refused rename records no step");
}

#[test]
fn a_material_or_plot_style_rename_is_refused_in_the_block_editor() {
    // The editor holds a copy of the drawing and saves only some of it back into the host, so a
    // drawing-wide rename there would commit in part (the host's own objects keep the old name).
    let mut s = with_materials();
    with_block_reference(&mut s);
    s.execute("bedit", &json!({ "name": "Blk" })).unwrap();
    renames_refused(&mut s, "material", "Steel", "Iron", "Block Editor");
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Steel", "Glass"]);
    let mut p = with_plot_styles();
    p.execute("bedit", &json!({ "name": "Blk" })).unwrap();
    renames_refused(&mut p, "plotstyle", "Pen1", "Ink", "Block Editor");
    p.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(plot_styles(p.doc().unwrap()), ["layer Pen1", "model Pen1", "model Pen2", "block pen1", "state Pen1", "current Pen1"]);
    // Once the editor is closed the same renames go through.
    said(&mut p, "-RENAME P Pen1 Ink\n");
    assert_eq!(p.doc().unwrap().layer("Walls").unwrap().plot_style, "Ink");
    said(&mut s, "-RENAME M Steel Iron\n");
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Iron", "Glass"]);
}

#[test]
fn a_material_or_plot_style_rename_is_refused_during_refedit() {
    // REFEDIT keeps what is outside its working set as it is, and REFCLOSE Discard is not a rollback
    // of a rename of the material dictionary or of plot styles that only layers or saved layer
    // states hold.
    let mut s = with_materials();
    let ins = with_block_reference(&mut s);
    s.execute("refedit", &json!({ "handle": ins.hex() })).unwrap();
    renames_refused(&mut s, "material", "Steel", "Iron", "REFEDIT");
    s.execute("refclose", &json!({ "save": false })).unwrap();
    said(&mut s, "-RENAME M Steel Iron\n");
    assert_eq!(material_names(s.doc().unwrap()), ["ByBlock", "ByLayer", "Global", "Iron", "Glass"]);
    let mut p = with_plot_styles();
    // A style only a saved layer state names: no object changes, so REFEDIT's own guard would not see it.
    let mut ghost = p.doc().unwrap().layer("Walls").unwrap().clone();
    ghost.plot_style = "Ghost".into();
    p.doc_mut().unwrap().layer_states.push(LayerState { name: "Only".into(), layers: vec![ghost], ..LayerState::default() });
    let ins = p.execute("insert", &json!({ "name": "Blk", "at": [20, 20] })).unwrap()["handle"].as_str().unwrap().to_string();
    p.execute("refedit", &json!({ "handle": ins })).unwrap();
    renames_refused(&mut p, "plotstyle", "Ghost", "Spirit", "REFEDIT");
    p.execute("refclose", &json!({ "save": false })).unwrap();
    said(&mut p, "-RENAME P Ghost Spirit\n");
    assert_eq!(p.doc().unwrap().layer_states[1].layers[0].plot_style, "Spirit");
}

#[test]
fn a_new_plot_style_name_a_kept_object_already_holds_is_refused() {
    // A preserved object names a plot style by the handle of its dictionary entry; saving writes
    // one entry per name. Renaming onto a name only such an object holds would give two handles
    // one name, so both would be written to the same entry.
    let mut s = with_plot_styles();
    let kept = Handle(0xFFC1);
    {
        let d = s.doc_mut().unwrap();
        let f = Arc::make_mut(&mut d.foreign);
        f.targets.insert(kept, ("NOD/ACAD_PLOTSTYLENAME".to_string(), "INK".to_string()));
        f.objects.push(ForeignObject { handle: Handle(0xFFC2), kind: "ACME_WIDGET".into(), tags: vec![RawTag { code: 390, value: "FFC1".into() }] });
    }
    let undo = s.state().unwrap().undo.len();
    let before = plot_styles(s.doc().unwrap());
    let targets = s.doc().unwrap().foreign.targets.clone();
    let err = s.execute("rename", &json!({ "table": "plotstyle", "from": "Pen2", "to": "ink" })).unwrap_err().to_string();
    assert!(err.contains("already exists"), "{err}");
    let told = said(&mut s, "-RENAME P Pen2 INK\n");
    assert!(says(&told, "already exists"), "{told:?}");
    assert_eq!(plot_styles(s.doc().unwrap()), before);
    assert_eq!(s.doc().unwrap().foreign.targets, targets, "the kept role is not re-keyed onto the kept name");
    assert_eq!(s.state().unwrap().undo.len(), undo, "a refused rename records no step");
    // A name nothing holds, kept or modelled, is still free: the source's role follows it.
    s.execute("rename", &json!({ "table": "plotstyle", "from": "Pen2", "to": "Free" })).unwrap();
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| e.common.plot_style == "Free").count(), 1);
}

#[test]
fn a_refused_material_at_the_prompts_ends_the_command() {
    // No new name can satisfy a missing MATERIAL object, so the command ends at the refusal and
    // the script input after it is dispatched as commands, not read as another destination name.
    let mut s = with_kept_materials();
    let undo = s.state().unwrap().undo.len();
    let n = s.log.len();
    let _ = s.cmdline("-RENAME M Glass Clear");
    assert!(s.running.is_none(), "still in the command: {}", s.prompt_text());
    assert!(says(&s.log[n..], "cannot be renamed"), "{:?}", &s.log[n..]);
    assert_eq!(s.state().unwrap().undo.len(), undo, "a refused rename records no step");
}

#[test]
fn a_plot_style_only_a_kept_role_holds_is_named_as_kept_when_it_is_refused() {
    // The role is a taken name (a rename onto it is refused) but not a style CADCraft can rename:
    // the refusal for it as a source says why, not "no plot style".
    let mut s = with_plot_styles();
    let f = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    f.targets.insert(Handle(0xFFC1), ("NOD/ACAD_PLOTSTYLENAME".to_string(), "INK".to_string()));
    let undo = s.state().unwrap().undo.len();
    let err = s.execute("rename", &json!({ "table": "plotstyle", "from": "ink", "to": "Free" })).unwrap_err().to_string();
    assert!(err.contains("kept") && !err.contains("no plot style"), "{err}");
    // At the prompts the command ends at the old name (so no new name is read).
    let n = s.log.len();
    let _ = s.cmdline("-RENAME P ink");
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(says(&s.log[n..], "kept") && !says(&s.log[n..], "Cannot find"), "{:?}", &s.log[n..]);
    let err = s.execute("rename", &json!({ "table": "plotstyle", "from": "Pen2", "to": "ink" })).unwrap_err().to_string();
    assert!(err.contains("already exists") && err.contains("kept"), "{err}");
    assert_eq!(s.state().unwrap().undo.len(), undo, "a refused rename records no step");
}

/// The block `Blk` of [`with_plot_styles`] as an attached xref's, its one entity holding `style`.
fn make_blk_an_xref(s: &mut Session, style: &str) {
    let d = s.doc_mut().unwrap();
    let blk = Arc::make_mut(d.blocks.get_mut("Blk").unwrap());
    blk.xref_path = Some("x.dxf".into());
    let h = blk.entities.iter().next().unwrap().handle;
    blk.entities.modify(h, |e: &mut cadcraft_engine::doc::Entity| e.common.plot_style = style.to_string());
}

/// An xref layer (`X|Name`, what loading an xref makes) holding plot style `style`.
fn add_xref_layer(s: &mut Session, style: &str) {
    let d = s.doc_mut().unwrap();
    let mut l = d.layer("Walls").unwrap().clone();
    l.name = "X|Walls".into();
    l.plot_style = style.into();
    d.layers.push(l);
}

#[test]
fn a_plot_style_only_an_xref_block_names_is_not_the_hosts() {
    // Loading an xref prefixes its layers and blocks, not the plot style names they hold. The writer
    // empties an xref's blocks, so a style only they name is not in the drawing that is saved.
    let mut s = with_plot_styles();
    make_blk_an_xref(&mut s, "XOnly");
    let undo = s.state().unwrap().undo.len();
    let err = s.execute("rename", &json!({ "table": "plotstyle", "from": "XOnly", "to": "Free" })).unwrap_err().to_string();
    assert!(err.contains("no plot style"), "{err}");
    // ... and the name is free in the host, so it can be taken.
    s.execute("rename", &json!({ "table": "plotstyle", "from": "Pen2", "to": "xonly" })).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
}

#[test]
fn a_plot_style_rename_leaves_an_xref_blocks_contents_as_they_are() {
    let mut s = with_plot_styles();
    make_blk_an_xref(&mut s, "Pen2");
    s.execute("rename", &json!({ "table": "plotstyle", "from": "Pen2", "to": "Free" })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.model.iter().filter(|e| e.common.plot_style == "Free").count(), 1, "the host's object follows");
    assert!(d.block("Blk").unwrap().entities.iter().all(|e| e.common.plot_style == "Pen2"), "an xref block is as its file has it");
}

#[test]
fn an_xref_layers_plot_style_renames_as_the_layer_is_saved_with_it() {
    // The saved drawing keeps an xref's layers (`X|Name`), so their plot styles are the host's to rename.
    let mut s = with_plot_styles();
    add_xref_layer(&mut s, "XLayer");
    s.execute("rename", &json!({ "table": "plotstyle", "from": "XLayer", "to": "Free" })).unwrap();
    assert_eq!(s.doc().unwrap().layer("X|Walls").unwrap().plot_style, "Free");
    let saved = groups(&cadcraft_io::write_dxf(s.doc().unwrap()));
    assert!(saved.iter().any(|(c, v)| c == "3" && v == "Free"), "the plot style dictionary has the new name");
    assert!(!saved.iter().any(|(c, v)| c == "3" && v == "XLayer"), "and not the old");
}
