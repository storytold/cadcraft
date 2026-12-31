//! A paste into another drawing brings every block the pasted objects need, not only those a
//! block reference draws: what an array keeps, the picture of a dimension kept as read, and
//! arrowheads (#5051). So do INSERT, IMPORT and the block library, from a file.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::clipboard;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Handle, Insert, RawTag, Unknown};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn line(s: &mut Session, length: f64) -> Value {
    run(s, "line", json!({ "points": [[0, 0], [length, 0]] }))["handles"].clone()
}

/// A row of a line of this length, whose two items are replaced with another line.
fn replaced_row(s: &mut Session, length: f64) -> Value {
    let [source, other] = [length, length + 0.5].map(|l| line(s, l));
    let row =
        run(s, "arrayrect", json!({ "handles": source, "rows": 1, "cols": 2, "rowSpacing": 1, "colSpacing": 50, "base": [0, 0] }))["handle"].clone();
    let items = json!([[0, 0, 0], [1, 0, 0]]);
    run(s, "arrayedit", json!({ "handle": row, "replace": { "handles": other, "base": [0, 0], "items": items } }));
    run(s, "erase", json!({ "handles": other }));
    row
}

/// The lengths of the lines object `e` of `d` draws.
fn drawn(d: &Drawing, e: &Entity) -> Vec<f64> {
    match &e.kind {
        EntityKind::Line(l) => vec![(l.b - l.a).len()],
        EntityKind::Insert(i) => lengths(d, &i.block),
        EntityKind::Unknown(u) => u.graphics.iter().flat_map(|g| drawn(d, g)).collect(),
        _ => Vec::new(),
    }
}

/// The lengths of the lines block `name` of `d` draws.
fn lengths(d: &Drawing, name: &str) -> Vec<f64> {
    d.block(name).into_iter().flat_map(|b| b.entities.iter()).flat_map(|e| drawn(d, e)).collect()
}

/// Copies `h`, then pastes it into the drawing that `target` opens: from CADCraft's own clipboard,
/// and as text from another window. Gives the drawing and the pasted object to `check`.
fn paste(s: &mut Session, h: &Value, target: impl Fn(&mut Session), mut check: impl FnMut(&mut Session, Handle)) {
    crate::refedit_xref::hooks();
    run(s, "copyclip", json!({ "handles": [h] }));
    let text = clipboard::system_text(s).unwrap();
    for window in [false, true] {
        let mut other = Session::new();
        if window {
            assert!(clipboard::load_system_text(&mut other, &text));
        }
        let s = if window { &mut other } else { &mut *s };
        target(s);
        let pasted = run(s, "pasteclip", json!({}))["handles"][0].as_str().and_then(Handle::parse_hex).unwrap();
        check(s, pasted);
    }
}

fn new_drawing(s: &mut Session) {
    run(s, "new", json!({ "metric": true }));
}

#[test]
fn a_pasted_array_keeps_the_objects_it_was_made_of() {
    // The second drawing has a row of its own, with the same generated block names.
    let targets: [fn(&mut Session); 2] = [new_drawing, |s| {
        new_drawing(s);
        replaced_row(s, 9.0);
    }];
    for target in targets {
        for edit in [json!({ "cols": 3 }), json!({ "reset": true })] {
            let mut s = Session::new();
            let row = replaced_row(&mut s, 2.0);
            paste(&mut s, &row, target, |s, pasted| {
                let mut p = edit.clone();
                p["handle"] = json!(pasted.hex());
                run(s, "arrayedit", p);
                let d = s.doc().unwrap();
                let expected = if edit.get("reset").is_some() { vec![2.0, 2.0] } else { vec![2.5, 2.5, 2.0] };
                assert_eq!(drawn(d, d.entity(pasted).unwrap()), expected, "{edit}");
            });
        }
    }
}

/// An arc length dimension as CADCraft keeps it, drawn from block `*D5` with a line of `length`.
fn with_kept_dimension(length: f64) -> (Drawing, Handle) {
    let mut s = Session::new();
    line(&mut s, length);
    let mut d = (**s.state().unwrap().drawing()).clone();
    let picture = Block { entities: std::mem::take(&mut d.model), anonymous: true, ..Block::new("*D5") };
    d.blocks.insert("*D5".into(), Arc::new(picture));
    let tags = [(100, "AcDbEntity"), (100, "AcDbDimension"), (2, "*D5"), (100, "AcDbArcDimension")];
    let tags = tags.map(|(code, value)| RawTag { code, value: value.into() }).to_vec();
    let h = d.new_handle();
    let picture = Entity::new(h, EntityKind::Insert(Insert { block: "*D5".into(), ..Insert::default() }));
    d.model.push(Entity::new(h, EntityKind::Unknown(Unknown { dxf_type: "ARC_DIMENSION".into(), tags, graphics: vec![picture] })));
    (d, h)
}

/// The lengths of the lines dimension `h` draws, which its block holds for a save. A paste
/// brings the dimension in as the editable arc-length dimension this set reads the class as,
/// naming the picture it was read with; an entity built as kept-as-read in the drawing itself
/// stays unknown, and keeps its own picture the same way.
fn kept_picture(d: &Drawing, h: Handle) -> Vec<f64> {
    let e = d.entity(h).unwrap();
    match &e.kind {
        EntityKind::Dimension(dm) => {
            let name = dm.block.as_ref().expect("its own picture block");
            let drawn = lengths(d, name);
            assert!(!drawn.is_empty(), "the picture came along");
            drawn
        }
        EntityKind::Unknown(u) => {
            let drawn = drawn(d, e);
            assert_eq!(lengths(d, u.dimension_block().unwrap()), drawn);
            drawn
        }
        _ => panic!("not kept"),
    }
}

#[test]
fn a_pasted_dimension_kept_as_read_keeps_its_own_picture() {
    let targets: [fn(&mut Session); 2] = [new_drawing, |s| {
        s.open_drawing(with_kept_dimension(9.0).0, "other", None);
    }];
    for target in targets {
        let (d, h) = with_kept_dimension(2.0);
        let mut s = Session::new();
        s.open_drawing(d, "plan", None);
        paste(&mut s, &json!(h.hex()), target, |s, pasted| {
            assert_eq!(kept_picture(s.doc().unwrap(), pasted), [2.0]);
        });
    }
}

/// The arrowhead blocks of the pasted dimension's style and of its overrides come along, but not
/// those of a style the drawing has already.
#[test]
fn a_pasted_dimension_brings_its_arrowheads() {
    // A dimension in a style of its own, whose arrowhead is ROSE; its leader's is THORN. Each
    // arrowhead is on a layer with its name.
    let garden = |s: &mut Session| {
        for name in ["ROSE", "THORN"] {
            let line = line(s, 1.0);
            run(s, "layer.new", json!({ "name": name }));
            run(s, "properties.set", json!({ "handles": line, "layer": name }));
            run(s, "block", json!({ "name": name, "base": [0, 0], "handles": line, "keep": "delete" }));
        }
        run(s, "dimstyle", json!({ "name": "Garden", "current": true, "DIMBLK": "ROSE" }));
        let dim = run(s, "dimlinear", json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] }))["handle"].clone();
        run(s, "dimoverride", json!({ "handles": [dim], "DIMLDRBLK": "THORN" }));
        dim
    };
    let mut s = Session::new();
    let dim = garden(&mut s);
    paste(&mut s, &dim, new_drawing, |s, _| {
        let d = s.doc().unwrap();
        assert_eq!(d.dim_style("Garden").unwrap().arrow_block, "ROSE");
        assert!(d.block("ROSE").is_some() && d.block("THORN").is_some());
    });
    let own_style = |s: &mut Session| {
        new_drawing(s);
        run(s, "dimstyle", json!({ "name": "Garden" }));
    };
    run(&mut s, "document.switch", json!({ "index": 0 }));
    paste(&mut s, &dim, own_style, |s, _| {
        let d = s.doc().unwrap();
        assert!(d.block("ROSE").is_none() && d.block("THORN").is_some());
        assert!(d.layer("ROSE").is_none() && d.layer("THORN").is_some());
    });
}

/// The objects of a file get the same blocks, in a drawing that has other ones with their names.
#[test]
fn a_file_brings_the_blocks_its_objects_need() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("paste-needed-blocks");
    let (row, dim) = (dir.path_str("row.dxf"), dir.path_str("dim.dxf"));
    let mut s = Session::new();
    replaced_row(&mut s, 2.0);
    run(&mut s, "saveas", json!({ "path": row }));
    s.open_drawing(with_kept_dimension(2.0).0, "plan", None);
    run(&mut s, "saveas", json!({ "path": dim }));
    if let Ok(bytes) = std::fs::read(&dim)
        && let Ok(d) = cadcraft_io::read_dxf(&bytes)
    {
        println!(
            "DBG-FILE: {:?}",
            d.model
                .iter()
                .map(|e| match &e.kind {
                    EntityKind::Dimension(dm) => format!("Dim block={:?}", dm.block),
                    EntityKind::Unknown(u) =>
                        format!("Unknown {} tags={:?}", u.dxf_type, u.tags.iter().filter(|t| t.code == 2).map(|t| &t.value).collect::<Vec<_>>()),
                    k => format!("{k:?}"),
                })
                .collect::<Vec<_>>()
        );
        println!("DBG-FILE *D5 present: {}", d.block("*D5").is_some());
    }

    new_drawing(&mut s);
    replaced_row(&mut s, 9.0);
    run(&mut s, "blocklibimport", json!({ "path": row, "name": "Row" }));
    let d = s.doc().unwrap();
    let EntityKind::Insert(i) = &d.block("Row").unwrap().entities.iter().next().unwrap().kind else { panic!("not an array") };
    assert_eq!(lengths(d, &d.block(&i.block).unwrap().array.as_ref().unwrap().source), [2.0]);

    for (cmd, p) in [("insert", json!({ "name": "*dim", "file": dim, "at": [0, 0] })), ("import", json!({ "path": dim }))] {
        s.open_drawing(with_kept_dimension(9.0).0, "other", None);
        let h = run(&mut s, cmd, p)["handles"][0].as_str().and_then(Handle::parse_hex).unwrap();
        assert_eq!(kept_picture(s.doc().unwrap(), h), [2.0], "{cmd}");
    }
}
