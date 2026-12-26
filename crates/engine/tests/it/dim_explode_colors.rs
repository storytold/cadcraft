//! EXPLODE gives each piece of a dimension the style colour it is drawn in (DIMCLRD, DIMCLRE,
//! DIMCLRT), as the dimension's `*D` block has it (issue #5081).

use cadcraft_engine::Session;
use cadcraft_engine::doc::color::Color;
use cadcraft_engine::doc::{Entity, EntityKind, Handle};
use serde_json::json;

/// The colour of each piece, in an order that does not depend on the order of the pieces.
fn colors<'a>(pieces: impl Iterator<Item = &'a Entity>) -> Vec<String> {
    let mut v: Vec<String> = pieces
        .map(|e| {
            let at = match &e.kind {
                EntityKind::Line(l) => format!("line {:?} {:?}", l.a, l.b),
                EntityKind::Solid(s) => format!("solid {:?}", s.corners),
                EntityKind::MText(m) => format!("text {:?}", m.insert),
                k => panic!("unexpected piece: {k:?}"),
            };
            format!("{at}: {:?}", e.common.color)
        })
        .collect();
    v.sort();
    v
}

/// Draw a dimension of colour 6 in a style with these colours, and return the colours of its
/// block's pieces and of the pieces EXPLODE leaves.
fn block_and_exploded(style: serde_json::Value) -> (Vec<String>, Vec<String>) {
    let mut s = Session::new();
    s.execute("dimstyle", &style).unwrap();
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [40, 0], "at": [20, 10]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    s.execute("chprop", &json!({"handles": [h.hex()], "color": 6})).unwrap();
    let d = s.doc().unwrap();
    let e = d.entity(h).unwrap();
    let EntityKind::Dimension(dm) = &e.kind else { panic!("not a dimension: {:?}", e.kind) };
    let block = colors(cadcraft_engine::render::dim_block_entities(d, dm, &e.common.layer, false).iter());
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    (block, colors(s.doc().unwrap().model.iter().map(|e| &**e)))
}

#[test]
fn exploded_dimension_pieces_keep_the_style_colors() {
    let (block, exploded) = block_and_exploded(json!({"name": "Standard", "DIMCLRD": 3, "DIMCLRE": 5, "DIMCLRT": 1}));
    assert_eq!(exploded, block);
}

/// A style colour of ByBlock is the dimension's own colour.
#[test]
fn exploded_dimension_with_byblock_style_colors_keeps_its_own_color() {
    let (block, exploded) = block_and_exploded(json!({"name": "Standard", "DIMCLRD": 0, "DIMCLRE": 0, "DIMCLRT": 0}));
    assert_eq!(exploded.len(), block.len());
    let own = format!(": {:?}", Color::Index(6));
    assert!(exploded.iter().all(|p| p.ends_with(&own)), "{exploded:?}");
}
