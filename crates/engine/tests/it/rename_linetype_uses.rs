//! RENAME of a linetype reaches every object and style that names it, not only layers and the
//! objects' own linetype: nothing may keep a name the drawing no longer has.

use cadcraft_doc::{EntityKind, Leader};
use cadcraft_engine::Session;
use cadcraft_engine::geom::Vec3;
use serde_json::{Value, json};

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The linetypes named by the attributes, the dimension and leader overrides and the multilines of `es`.
fn named(es: &cadcraft_doc::EntityStore) -> Vec<String> {
    es.iter()
        .flat_map(|e| match &e.kind {
            EntityKind::Insert(i) => i.attribs.iter().filter_map(|a| a.props.linetype.clone()).collect(),
            EntityKind::Dimension(d) => d.overrides.values().filter_map(|v| v.as_str().map(String::from)).collect(),
            EntityKind::Leader(l) => l.overrides.values().filter_map(|v| v.as_str().map(String::from)).collect(),
            EntityKind::MLine(m) => m.def.elements.iter().map(|e| e.linetype.clone()).collect(),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn a_renamed_linetype_is_followed_inside_objects_and_styles() {
    let mut s = Session::new();
    run(&mut s, "linetype", json!({ "load": "DASHED" }));
    run(&mut s, "mlstyle", json!({ "name": "WALL", "elements": [{ "offset": 0, "linetype": "DASHED" }] }));
    run(&mut s, "mline", json!({ "points": [[0, 0], [50, 0]], "style": "WALL" }));
    let dim = run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] }))["handle"].clone();
    run(&mut s, "dimoverride", json!({ "handles": [dim], "DIMLTYPE": "DASHED" }));
    run(&mut s, "attdef", json!({ "tag": "NR", "default": "7", "at": [0, 0], "height": 2 }));
    let def = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    run(&mut s, "-block", json!({ "name": "TAG", "base": [0, 0], "handles": [def] }));
    run(&mut s, "insert", json!({ "name": "TAG", "at": [0, 30] }));
    let d = s.doc_mut().unwrap();
    d.dim_styles[0].ext_linetype1 = "DASHED".into();
    let insert = d.model.iter().last().unwrap().handle;
    d.modify_entity(insert, |e| {
        let EntityKind::Insert(i) = &mut e.kind else { panic!("a block reference") };
        i.attribs[0].props.linetype = Some("Dashed".into());
    })
    .unwrap();
    let leader = Leader {
        vertices: vec![Vec3::ZERO, Vec3::new(5.0, 5.0, 0.0)],
        style: "Standard".into(),
        overrides: serde_json::Map::from_iter([("extLinetype2".into(), json!("DASHED"))]),
        arrow: true,
        spline: false,
    };
    d.add(&cadcraft_doc::Space::Model, Default::default(), EntityKind::Leader(leader)).unwrap();
    // The same objects inside a block definition too.
    let all: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    run(&mut s, "copy", json!({ "handles": all, "from": [0, 0], "to": [0, 100] }));
    run(&mut s, "-block", json!({ "name": "GROUPED", "base": [0, 0], "handles": all }));

    run(&mut s, "rename", json!({ "table": "linetype", "from": "DASHED", "to": "TIRETS" }));

    let d = s.doc().unwrap();
    for es in [&d.model, &d.block("GROUPED").unwrap().entities] {
        assert_eq!(named(es), ["TIRETS"; 4], "attribute, dimension and leader overrides, multiline");
    }
    assert_eq!(d.dim_styles[0].ext_linetype1, "TIRETS");
    let wall = d.mline_styles.iter().find(|t| t.name == "WALL").unwrap();
    assert_eq!(wall.elements[0].linetype, "TIRETS");
}

/// The header's dimension variables follow with the current style, so new dimensions take on no
/// override; one that does differ from the style stays an override, under the new name.
#[test]
fn dimension_variables_follow_a_renamed_linetype() {
    let mut s = Session::new();
    run(&mut s, "linetype", json!({ "load": "DASHED" }));
    let d = s.doc_mut().unwrap();
    d.header.set_str("DIMSTYLE", "Standard");
    d.dim_styles.by_name_mut("Standard").unwrap().dim_linetype = "DASHED".into();
    d.header.set_str("DIMLTYPE", "DASHED");
    d.header.set_str("DIMLTEX1", "DASHED");
    run(&mut s, "rename", json!({ "table": "linetype", "from": "DASHED", "to": "TIRETS" }));
    let overrides = s.doc().unwrap().dim_overrides();
    assert_eq!(overrides.get("dimLinetype"), None, "the variable agrees with the style");
    assert_eq!(overrides.get("extLinetype1"), Some(&json!("TIRETS")));
}

/// Another program's file can define two linetypes whose names differ only in spaces: a rename
/// follows the one it names and leaves the other's objects.
#[test]
fn a_rename_tells_linetypes_apart_by_their_spaces() {
    for (from, kept) in [("Gap", " Gap "), (" Gap ", "Gap")] {
        let mut s = Session::new();
        run(&mut s, "linetype", json!({ "load": "DASHED" }));
        let dim = run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] }))["handle"].clone();
        let dim = cadcraft_doc::Handle::parse_hex(dim.as_str().unwrap()).unwrap();
        let d = s.doc_mut().unwrap();
        let dashed = d.linetype("DASHED").unwrap().clone();
        for name in [from, kept] {
            d.linetypes.push(cadcraft_doc::Linetype { name: name.into(), ..dashed.clone() });
        }
        d.modify_entity(dim, |e| {
            e.common.linetype = kept.into();
            let EntityKind::Dimension(dm) = &mut e.kind else { panic!("a dimension") };
            dm.overrides = serde_json::Map::from_iter([("dimLinetype".into(), json!(from)), ("extLinetype1".into(), json!(kept))]);
        })
        .unwrap();
        run(&mut s, "rename", json!({ "table": "linetype", "from": from, "to": "Third" }));
        let d = s.doc().unwrap();
        assert_eq!(d.entity(dim).unwrap().common.linetype, kept);
        assert_eq!(named(&d.model), ["Third", kept], "renaming {from:?}");
    }
}

/// During REFEDIT a rename must not touch an object outside the working set that names another
/// linetype, even one whose name differs only in spaces: the guard takes any copy of such an
/// object for an edit, and refuses the command.
#[test]
fn a_rename_during_refedit_leaves_objects_on_a_space_padded_name_alone() {
    let mut s = Session::new();
    run(&mut s, "linetype", json!({ "load": "DASHED" }));
    let line = |s: &mut Session, y: i32| {
        let r = run(s, "line", json!({ "points": [[0, y], [10, y]] }));
        s.set_selection(Vec::new());
        cadcraft_doc::Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap()
    };
    let (inside, host) = (line(&mut s, 0), line(&mut s, 40));
    run(&mut s, "block", json!({ "name": "B", "base": [0, 0], "handles": [inside.hex()], "keep": "delete" }));
    let ins = run(&mut s, "insert", json!({ "name": "B", "at": [20, 0] }))["handle"].clone();
    s.set_selection(Vec::new());
    let d = s.doc_mut().unwrap();
    let dashed = d.linetype("DASHED").unwrap().clone();
    for name in ["Gap", " Gap "] {
        d.linetypes.push(cadcraft_doc::Linetype { name: name.into(), ..dashed.clone() });
    }
    d.modify_entity(host, |e| e.common.linetype = " Gap ".into()).unwrap();
    run(&mut s, "refedit", json!({ "handle": ins }));
    run(&mut s, "rename", json!({ "table": "linetype", "from": "Gap", "to": "Third" }));
    let d = s.doc().unwrap();
    assert_eq!(d.entity(host).unwrap().common.linetype, " Gap ");
    assert!(d.linetype("Third").is_some());
}
