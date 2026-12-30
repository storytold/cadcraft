//! RENAME of a block that dimensions and leaders use as an arrowhead: every place naming it
//! follows, and the saved drawing still has the arrowhead.

use std::sync::Arc;

use cadcraft_doc::{Block, DimStyle, Drawing, EntityKind, Leader, Space, XrefStatus};
use cadcraft_engine::Session;
use cadcraft_engine::geom::Vec3;
use serde_json::{Value, json};

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A drawing with block PIN, and a dimension and a leader that override their arrowhead with it.
fn pinned() -> Session {
    let mut s = Session::new();
    run(&mut s, "circle", json!({ "center": [0, 0], "radius": 1 }));
    let circle = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    run(&mut s, "-block", json!({ "name": "PIN", "base": [0, 0], "handles": [circle] }));
    let dim = run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 10] }))["handle"].clone();
    run(&mut s, "dimoverride", json!({ "handles": [dim], "DIMBLK": "PIN" }));
    let leader = Leader {
        vertices: vec![Vec3::ZERO, Vec3::new(5.0, 5.0, 0.0)],
        style: "Standard".into(),
        overrides: serde_json::Map::from_iter([("leaderArrowBlock".into(), json!("PIN"))]),
        arrow: true,
        spline: false,
    };
    s.doc_mut().unwrap().add(&Space::Model, Default::default(), EntityKind::Leader(leader)).unwrap();
    s
}

/// The arrowheads the dimensions and leaders of `es` override.
fn arrows(es: &cadcraft_doc::EntityStore) -> Vec<String> {
    es.iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(d) => d.overrides.get("arrowBlock"),
            EntityKind::Leader(l) => l.overrides.get("leaderArrowBlock"),
            _ => None,
        })
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

#[test]
fn a_renamed_block_stays_the_arrowhead_of_dimensions_and_leaders() {
    let mut s = pinned();
    // The same objects inside a block definition too.
    let all: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    run(&mut s, "copy", json!({ "handles": all, "from": [0, 0], "to": [0, 100] }));
    run(&mut s, "-block", json!({ "name": "GROUPED", "base": [0, 0], "handles": all }));
    run(&mut s, "insert", json!({ "name": "GROUPED", "at": [0, 0] }));
    s.doc_mut().unwrap().dim_styles.push(DimStyle { name: "PINNED".into(), leader_arrow_block: "PIN".into(), ..Default::default() });

    run(&mut s, "rename", json!({ "table": "block", "from": "PIN", "to": "MARK" }));

    let saved = cadcraft_io::write_dxf(s.doc().unwrap());
    let reopened: Drawing = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
    for d in [s.doc().unwrap(), &reopened] {
        for es in [&d.model, &d.block("GROUPED").unwrap().entities] {
            assert_eq!(arrows(es), ["MARK"; 2], "the dimension's and the leader's override");
        }
        assert_eq!(d.dim_style("PINNED").unwrap().leader_arrow_block, "MARK");
    }
}

/// The dimension variables follow with the current style, so new dimensions take on no override.
#[test]
fn dimension_variables_follow_a_renamed_arrowhead() {
    let mut s = pinned();
    let d = s.doc_mut().unwrap();
    d.header.set_str("DIMSTYLE", "Standard");
    let st = d.dim_styles.by_name_mut("Standard").unwrap();
    st.arrow_block = "PIN".into();
    st.leader_arrow_block = "PIN".into();
    d.header.set_str("DIMBLK", "PIN");
    d.header.set_str("DIMLDRBLK", "PIN");
    run(&mut s, "rename", json!({ "table": "block", "from": "PIN", "to": "MARK" }));
    let overrides = s.doc().unwrap().dim_overrides();
    assert_eq!((overrides.get("arrowBlock"), overrides.get("leaderArrowBlock")), (None, None));
}

/// An arrowhead named inside an xref is a block of the xref's own file: renaming this drawing's
/// block of that name leaves it, or REFCLOSE would write a name the file doesn't have.
#[test]
fn an_xrefs_arrowheads_keep_their_name() {
    let mut s = pinned();
    let d = s.doc_mut().unwrap();
    let mut site = Block::new("site");
    site.entities = d.model.clone();
    site.xref_path = Some("site.dxf".into());
    site.xref_status = XrefStatus::Loaded;
    d.blocks.insert("site".into(), Arc::new(site));
    run(&mut s, "rename", json!({ "table": "block", "from": "PIN", "to": "MARK" }));
    let d = s.doc().unwrap();
    assert_eq!(arrows(&d.block("site").unwrap().entities), ["PIN"; 2]);
    assert_eq!(arrows(&d.model), ["MARK"; 2]);
}

/// REFSET Remove keeps what it takes out of a block's REFEDIT apart from the drawing, and
/// REFCLOSE Save writes that copy into the block.
#[test]
fn an_object_taken_out_of_a_refedit_follows_a_renamed_block() {
    let mut s = pinned();
    run(&mut s, "insert", json!({ "name": "PIN", "at": [20, 20] }));
    let all: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    run(&mut s, "-block", json!({ "name": "GROUPED", "base": [0, 0], "handles": all }));
    let insert = run(&mut s, "insert", json!({ "name": "GROUPED", "at": [0, 0] }))["handle"].clone();
    let working = run(&mut s, "refedit", json!({ "handle": insert }))["working"].clone();
    run(&mut s, "refset", json!({ "remove": working }));
    run(&mut s, "rename", json!({ "table": "block", "from": "PIN", "to": "MARK" }));
    run(&mut s, "refclose", json!({ "option": "save" }));

    let block = &s.doc().unwrap().block("GROUPED").unwrap().entities;
    assert_eq!(arrows(block), ["MARK"; 2], "the dimension's and the leader's override");
    let references: Vec<&str> = block
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i.block.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(references, ["MARK"]);
}

#[test]
fn padded_insert_default_is_a_distinct_block() {
    let mut s = pinned();
    let d = s.doc_mut().unwrap();
    d.blocks.insert(" PIN ".into(), Arc::new(Block::new(" PIN ")));
    d.header.set_str("INSNAME", " PIN ");
    run(&mut s, "rename", json!({"table":"block","from":"PIN","to":"MARK"}));
    assert_eq!(s.doc().unwrap().header.str("INSNAME", ""), " PIN ");
}

#[test]
fn padded_arrow_style_tracks_the_trimmed_block() {
    let mut s = pinned();
    s.doc_mut().unwrap().dim_styles.push(DimStyle { name: "Pinned".into(), leader_arrow_block: " PIN ".into(), ..Default::default() });
    run(&mut s, "rename", json!({"table":"block","from":"PIN","to":"MARK"}));
    assert_eq!(s.doc().unwrap().dim_style("Pinned").unwrap().leader_arrow_block, "MARK");
}

#[test]
fn dependent_style_keeps_its_own_arrow() {
    let mut s = pinned();
    s.doc_mut().unwrap().dim_styles.push(DimStyle { name: "Site|Pinned".into(), leader_arrow_block: "PIN".into(), ..Default::default() });
    run(&mut s, "rename", json!({"table":"block","from":"PIN","to":"MARK"}));
    assert_eq!(s.doc().unwrap().dim_style("Site|Pinned").unwrap().leader_arrow_block, "PIN");
}

/// Arrowhead variables inherited from the current xref style stay with it, so new dimensions
/// do not take on an override.
#[test]
fn arrow_variables_of_a_current_xref_style_keep_their_name() {
    let mut s = pinned();
    let d = s.doc_mut().unwrap();
    d.dim_styles.push(DimStyle { name: "Site|Pinned".into(), leader_arrow_block: "PIN".into(), ..Default::default() });
    d.header.set_str("DIMSTYLE", "Site|Pinned");
    d.header.set_str("DIMLDRBLK", "PIN");
    run(&mut s, "rename", json!({"table":"block","from":"PIN","to":"MARK"}));
    let d = s.doc().unwrap();
    assert_eq!(d.header.str("DIMLDRBLK", ""), "PIN");
    assert_eq!(d.dim_overrides().get("leaderArrowBlock"), None);
}

#[test]
fn arrow_overrides_of_a_current_xref_style_follow_rename() {
    let mut s = pinned();
    s.doc_mut().unwrap().dim_styles.push(DimStyle { name: "Site|Pinned".into(), arrow_block2: "PIN".into(), ..Default::default() });
    run(&mut s, "dimstyle.current", json!({ "name": "Site|Pinned" }));
    // DIMBLK2 differs from the style even though the block lookup trims the name.
    run(&mut s, "dimstyle.overrides", json!({ "DIMBLK": "PIN", "DIMBLK1": "PIN", "DIMBLK2": " PIN ", "DIMLDRBLK": "PIN" }));
    run(&mut s, "rename", json!({ "table": "block", "from": "PIN", "to": "MARK" }));
    run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [50, 0], "at": [0, 20] }));

    let d = s.doc().unwrap();
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    for drawing in [d, &reopened] {
        let EntityKind::Dimension(dim) = &drawing.model.iter().last().unwrap().kind else { panic!("expected the new dimension") };
        for field in ["arrowBlock", "arrowBlock1", "arrowBlock2", "leaderArrowBlock"] {
            assert_eq!(dim.overrides.get(field), Some(&json!("MARK")), "{field}");
        }
    }
}

#[test]
fn numeric_arrow_header_follows_rename() {
    let mut s = pinned();
    run(&mut s, "rename", json!({"table":"block","from":"PIN","to":"123"}));
    s.doc_mut().unwrap().header.set_i64("DIMBLK", 123);
    run(&mut s, "rename", json!({"table":"block","from":"123","to":"MARK"}));
    assert_eq!(s.doc().unwrap().header.str("DIMBLK", ""), "MARK");
}

#[test]
fn builtin_arrow_shape_survives_rename_and_reload() {
    use cadcraft_render::Arrowhead;
    let mut s = pinned();
    run(&mut s, "rename", json!({"table":"block","from":"PIN","to":"_DOT"}));
    run(&mut s, "rename", json!({"table":"block","from":"_DOT","to":"MARK"}));
    let d = s.doc().unwrap();
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    for drawing in [d, &reopened] {
        let names = arrows(&drawing.model);
        assert_eq!(names.len(), 2);
        for name in names {
            assert_eq!(Arrowhead::parse(&name), Arrowhead::Dot);
        }
    }
}
