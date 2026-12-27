//! The lines of a dimension's `*D` block and the pieces EXPLODE leaves have the lineweight and
//! linetype they are drawn with (DIMLWD, DIMLWE, DIMLTYPE, DIMLTEX1, DIMLTEX2).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Entity, EntityKind, Handle, Lineweight};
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
