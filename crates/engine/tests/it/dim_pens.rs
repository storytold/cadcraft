//! The lines of a dimension's `*D` block and the pieces EXPLODE leaves have the lineweight and
//! linetype they are drawn with (DIMLWD, DIMLWE, DIMLTYPE, DIMLTEX1, DIMLTEX2).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Handle, Lineweight, Space};
use cadcraft_engine::render;
use serde_json::json;

type Pen = (Lineweight, String);

/// A linear dimension from (0, 0) to (40, 0) with its line at y = 10, lineweight 0.70 and
/// linetype CENTER of its own, in a style with these variables. Returns its handle.
fn dimension(s: &mut Session, style: serde_json::Value) -> Handle {
    for name in ["DASHED", "HIDDEN", "CENTER", "PHANTOM"] {
        s.execute("linetype", &json!({"load": name})).unwrap();
    }
    s.execute("dimstyle", &style).unwrap();
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [40, 0], "at": [20, 10]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    s.execute("chprop", &json!({"handles": [h.hex()], "lineweight": 0.7, "linetype": "CENTER"})).unwrap();
    h
}

/// The pens of the lines among `pieces`: of the dimension line, the first extension line and the
/// second, each of which must be there and have one pen.
fn pens<'a>(pieces: impl Iterator<Item = &'a Entity>) -> [Pen; 3] {
    let mut found: [Vec<Pen>; 3] = Default::default();
    for e in pieces {
        let EntityKind::Line(l) = &e.kind else { continue };
        let at = if (l.a.y - l.b.y).abs() < 1e-9 {
            0
        } else if l.a.x < 20.0 {
            1
        } else {
            2
        };
        found[at].push((e.common.lineweight, e.common.linetype.to_ascii_uppercase()));
    }
    found.map(|mut v| {
        v.dedup();
        assert_eq!(v.len(), 1, "one pen for each line: {v:?}");
        v.remove(0)
    })
}

fn block_pens(s: &Session, h: Handle) -> [Pen; 3] {
    let d = s.doc().unwrap();
    let e = d.entity(h).unwrap();
    let EntityKind::Dimension(dm) = &e.kind else { panic!("not a dimension: {:?}", e.kind) };
    pens(cadcraft_engine::render::dim_block_entities(d, dm, &e.common.layer, false).iter())
}

fn exploded_pens(s: &mut Session, h: Handle) -> [Pen; 3] {
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    pens(s.doc().unwrap().model.iter().map(|e| &**e))
}

fn pen(lw: Lineweight, lt: &str) -> Pen {
    (lw, lt.to_string())
}

fn own_style() -> serde_json::Value {
    json!({"name": "Standard", "DIMLWD": 50, "DIMLWE": 13, "DIMLTYPE": "PHANTOM", "DIMLTEX1": "DASHED", "DIMLTEX2": "HIDDEN"})
}

fn own_pens() -> [Pen; 3] {
    [pen(Lineweight::Mm100(50), "PHANTOM"), pen(Lineweight::Mm100(13), "DASHED"), pen(Lineweight::Mm100(13), "HIDDEN")]
}

#[test]
fn dimension_block_lines_have_the_style_lineweights_and_linetypes() {
    let mut s = Session::new();
    let h = dimension(&mut s, own_style());
    assert_eq!(block_pens(&s, h), own_pens());
}

#[test]
fn exploded_dimension_lines_have_the_style_lineweights_and_linetypes() {
    let mut s = Session::new();
    let h = dimension(&mut s, own_style());
    assert_eq!(exploded_pens(&mut s, h), own_pens());
}

/// ByBlock in the style (the default) stays ByBlock in the block, whose reference is the
/// dimension, and becomes the dimension's own lineweight and linetype when exploded.
#[test]
fn byblock_dimension_pens_are_byblock_in_the_block_and_the_dimensions_own_when_exploded() {
    let mut s = Session::new();
    let h = dimension(&mut s, json!({"name": "Standard", "DIMLWD": -2, "DIMLWE": -2, "DIMLTYPE": "", "DIMLTEX1": "ByBlock", "DIMLTEX2": ""}));
    let by_block = pen(Lineweight::ByBlock, "BYBLOCK");
    assert_eq!(block_pens(&s, h), [by_block.clone(), by_block.clone(), by_block]);
    let own = pen(Lineweight::Mm100(70), "CENTER");
    assert_eq!(exploded_pens(&mut s, h), [own.clone(), own.clone(), own]);
}

/// A file can define both `Gap` and ` Gap `: a dimension is drawn with the one it names, also after
/// PURGE removes the other. With only `Gap` there, ` Gap ` still finds it, and PURGE keeps it.
#[test]
fn a_dimension_is_drawn_with_the_linetype_of_the_name_it_has_spaces_included() {
    let mut s = Session::new();
    let h = dimension(&mut s, own_style());
    s.execute("dimoverride", &json!({"handles": [h.hex()], "DIMLTYPE": " Gap "})).unwrap();
    let d = s.doc_mut().unwrap();
    let dashed = d.linetype("DASHED").unwrap().clone();
    let solid = d.linetype("Continuous").unwrap().clone();
    let [padded, plain] = [(" Gap ", dashed), ("Gap", solid)].map(|(name, lt)| cadcraft_engine::doc::Linetype { name: name.into(), ..lt });
    d.linetypes.push(plain.clone());
    let solid_line = drawn(d);
    d.linetypes.push(padded);
    let dashed_line = drawn(d);
    assert_ne!(dashed_line, solid_line, "\" Gap \" is dashed");
    assert_eq!(block_pens(&s, h)[0].1, " GAP ");
    s.execute("purge", &json!({"type": "linetypes"})).unwrap();
    let d = s.doc_mut().unwrap();
    assert!(d.linetype("Gap").is_none());
    assert_eq!(drawn(d), dashed_line);

    d.linetypes.retain(|t| t.name != " Gap ");
    d.linetypes.push(plain);
    s.execute("purge", &json!({"type": "linetypes"})).unwrap();
    assert!(s.doc().unwrap().linetype("Gap").is_some());
    assert_eq!(block_pens(&s, h)[0].1, "GAP");
}

/// PURGE follows the same rule for a dimension style and the header's variable, which new dimensions
/// take on.
#[test]
fn purge_keeps_the_linetype_a_dimension_style_is_drawn_with_spaces_included() {
    for (defined, kept) in [(&["Gap", " Gap "][..], " Gap "), (&["Gap"], "Gap")] {
        for in_style in [true, false] {
            let mut s = Session::new();
            s.execute("linetype", &json!({"load": "DASHED"})).unwrap();
            let d = s.doc_mut().unwrap();
            let dashed = d.linetype("DASHED").unwrap().clone();
            for name in defined {
                d.linetypes.push(cadcraft_engine::doc::Linetype { name: (*name).into(), ..dashed.clone() });
            }
            if in_style {
                d.dim_styles.iter_mut().for_each(|t| t.ext_linetype1 = " Gap ".into());
            } else {
                d.header.set_str("DIMLTEX1", " Gap ");
            }
            s.execute("purge", &json!({"type": "linetypes"})).unwrap();
            let left: Vec<&str> = s.doc().unwrap().linetypes.iter().map(|t| t.name.as_str()).filter(|n| n.trim() == "Gap").collect();
            assert_eq!(left, [kept], "{defined:?}, in the style: {in_style}");
        }
    }
}

/// A pasted dimension is drawn as it was where it was copied, also when its override names `Gap`
/// with spaces and the drawing pasted into has a linetype of that very name.
#[test]
fn a_pasted_dimension_keeps_the_linetype_its_override_was_drawn_with() {
    let mut s = Session::new();
    let h = dimension(&mut s, own_style());
    let d = s.doc_mut().unwrap();
    let gap = cadcraft_engine::doc::Linetype { name: "Gap".into(), ..d.linetype("DASHED").unwrap().clone() };
    d.linetypes.push(gap);
    s.execute("dimoverride", &json!({"handles": [h.hex()], "DIMLTYPE": " Gap "})).unwrap();
    s.execute("copyclip", &json!({"handles": [h.hex()]})).unwrap();
    s.execute("new", &json!({})).unwrap();
    let d = s.doc_mut().unwrap();
    let solid = cadcraft_engine::doc::Linetype { name: " Gap ".into(), ..d.linetype("Continuous").unwrap().clone() };
    d.linetypes.push(solid);
    s.execute("pasteclip", &json!({"at": [0, 0]})).unwrap();
    let pasted = s.doc().unwrap().model.iter().last().unwrap().handle;
    assert_eq!(block_pens(&s, pasted)[0].1, "GAP");
}

/// A linetype name a file brought without the linetype draws solid: no piece refers to it.
#[test]
fn dimension_pieces_do_not_refer_to_a_missing_linetype() {
    let mut s = Session::new();
    let h = dimension(&mut s, own_style());
    let mut d = s.doc().unwrap().clone();
    let e = d.entity(h).unwrap().clone();
    let EntityKind::Dimension(dm) = &e.kind else { panic!("not a dimension: {:?}", e.kind) };
    for style in &mut d.dim_styles {
        style.dim_linetype = "GONE".into();
    }
    let lines = pens(cadcraft_engine::render::dim_block_entities(&d, dm, &e.common.layer, false).iter());
    assert_eq!(lines[0].1, "CONTINUOUS");
}

/// The lines `d` draws, its text left out: the colour, lineweight and points of each (so each
/// dash of a patterned line), in an order that doesn't depend on the objects' order.
fn drawn(d: &Drawing) -> Vec<String> {
    let options = render::Options { text: false, lineweights: true, linetypes: true, ..render::Options::default() };
    let list = render::build(d, &Space::Model, &options);
    let lines = list.prims.iter().filter(|p| matches!(p.kind, render::Kind::Polyline));
    let mut out: Vec<String> = lines.map(|p| format!("{:?} {} {:?}", p.color, p.lw, list.points(p))).collect();
    out.sort();
    out
}

/// `d` with dimension `h` linked to a `*D` block made for it now, as it is after a save and reopen.
fn with_its_block(d: &Drawing, h: Handle) -> Drawing {
    let mut d = d.clone();
    let e = d.entity(h).unwrap().clone();
    let EntityKind::Dimension(dm) = &e.kind else { panic!("not a dimension: {:?}", e.kind) };
    let mut block = Block::new("*D1");
    for piece in render::dim_block_entities(&d, dm, &e.common.layer, false) {
        block.entities.push(Entity { handle: d.new_handle(), ..piece });
    }
    d.blocks.insert("*D1".into(), Arc::new(block));
    d.model.modify(h, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some("*D1".into());
        }
    });
    d
}

fn on_a_layer_with_pens(s: &mut Session) -> Handle {
    let h = dimension(s, json!({"name": "Standard"}));
    s.execute("layer", &json!({"new": "Pens", "linetype": "DASHED", "lineweight": 0.5})).unwrap();
    s.execute("chprop", &json!({"handles": [h.hex()], "layer": "Pens", "lineweight": "ByLayer", "linetype": "ByLayer"})).unwrap();
    h
}

/// An angular dimension whose dimension line, an arc, is dashed by its style.
fn angular_with_a_dashed_arc(s: &mut Session) -> Handle {
    s.execute("linetype", &json!({"load": "DASHED"})).unwrap();
    s.execute("dimstyle", &json!({"name": "Standard", "DIMLTYPE": "DASHED", "DIMLWD": 50})).unwrap();
    let r = s.execute("dimangular", &json!({"vertex": [0, 0], "p1": [100, 0], "p2": [0, 100], "at": [30, 30]})).unwrap();
    Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
}

/// A linear dimension with a DIMINSPECT frame, dashed by its style, round ends included.
fn with_a_dashed_inspection_frame(s: &mut Session) -> Handle {
    s.execute("linetype", &json!({"load": "DASHED"})).unwrap();
    s.execute("dimstyle", &json!({"name": "Standard", "DIMLTYPE": "DASHED", "DIMLWD": 50, "DIMTXT": 8})).unwrap();
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [200, 0], "at": [100, 60]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    s.execute("diminspect", &json!({"handles": [h.hex()], "label": "A", "rate": "50%"})).unwrap();
    h
}

/// An arc length dimension with its symbol, a small arc, over the text (DIMARCSYM 1), dashed by
/// its style.
fn arc_length_with_a_dashed_symbol(s: &mut Session) -> Handle {
    s.execute("linetype", &json!({"load": "DASHED"})).unwrap();
    s.execute("dimstyle", &json!({"name": "Standard", "DIMLTYPE": "DASHED", "DIMLWD": 50, "DIMTXT": 8, "DIMARCSYM": 1})).unwrap();
    s.execute("arc", &json!({"center": [0, 0], "radius": 100, "start": 0, "end": 90})).unwrap();
    let arc = s.doc().unwrap().model.last().unwrap().handle;
    let r = s.execute("dimarc", &json!({"handle": arc.hex(), "at": [90, 90]})).unwrap();
    Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
}

/// Drawn from its `*D` block, and as the pieces EXPLODE leaves, a dimension's lines look as the
/// dimension draws them: the same lineweights, and the same dashes in the same places, also
/// along a dimension line that is an arc and along the marks drawn with the text.
#[test]
fn dimension_lines_look_the_same_from_the_block_and_exploded() {
    type Setup = fn(&mut Session) -> Handle;
    let cases: [(&str, Setup); 6] = [
        ("pens of the style", |s| dimension(s, own_style())),
        ("pens of the dimension", |s| dimension(s, json!({"name": "Standard"}))),
        ("pens of the layer", on_a_layer_with_pens),
        ("a dashed arc", angular_with_a_dashed_arc),
        ("a dashed inspection frame", with_a_dashed_inspection_frame),
        ("a dashed arc length symbol", arc_length_with_a_dashed_symbol),
    ];
    let mut differ = Vec::new();
    for (case, setup) in cases {
        let mut s = Session::new();
        let h = setup(&mut s);
        let live = drawn(s.doc().unwrap());
        assert!(live.len() > 3, "{case}: dashes are drawn");
        let block = drawn(&with_its_block(s.doc().unwrap(), h));
        if block != live {
            differ.push(format!("{case}: {} lines from the block, {} live", block.len(), live.len()));
        }
        s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
        let exploded = drawn(s.doc().unwrap());
        if exploded != live {
            differ.push(format!("{case}: {} lines exploded, {} live", exploded.len(), live.len()));
        }
    }
    assert!(differ.is_empty(), "{differ:#?}");
}
