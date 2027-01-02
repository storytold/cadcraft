//! A dimension's `*D` block, the picture of the dimension a file carries, holds the text below
//! the dimension line (after `\X`) as the text that is drawn: its braces and backslashes are
//! characters, not MTEXT formatting.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::color::Rgb;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Handle, Space};
use cadcraft_engine::render;
use serde_json::json;

#[test]
fn block_text_below_the_line_keeps_its_braces_and_backslashes() {
    let mut s = Session::new();
    let p = json!({"p1": [0, 0], "p2": [40, 0], "at": [20, 10], "text": "<>\\X\\{REF\\} A\\\\B\\PC"});
    let r = s.execute("dimlinear", &p).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let e = d.entity(h).unwrap();
    let EntityKind::Dimension(dm) = &e.kind else { panic!("not a dimension: {:?}", e.kind) };
    let (below, _) = cadcraft_engine::render::dimension_in(d, dm).below.expect("the dimension has text below its line");
    assert!(below.contains('{') && below.contains('}') && below.contains('\\') && below.contains('\n'), "drawn below the line: {below:?}");
    let block = cadcraft_engine::render::dim_block_entities(d, dm, &e.common.layer, false);
    let texts: Vec<&str> = block
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::MText(m) => Some(m.contents.as_str()),
            _ => None,
        })
        .collect();
    let written = texts.last().expect("the MTEXT of the part below");
    assert_eq!(cadcraft_engine::fonts::plain_mtext(written), below, "the MTEXT {written:?}");
}

/// Texts with a part below the line that is formatted, or whose characters look like formatting.
pub(crate) const BELOW: [&str; 12] = [
    "<>\\X{\\C1;REF}",
    "<>\\X\\c65280;REF",
    "<>\\XA {\\C1;B} C\\P{\\C3;D}",
    // A group opened above the line: the part below is drawn without it.
    "{\\C1;<>\\XREF}",
    "{\\C1;<>\\XA{\\C3;B}} C}",
    "REF\\X{\\C1;<>}",
    "<>\\X{\\H0.7x;\\S1/2;} {\\W2;W}\\LU\\l",
    "<>\\X{\\C1;\\{A\\}} B\\\\C1;",
    "<>\\X%%c6 {\\C1;⌀7} 45%%d 5%%%",
    "<>\\X%{\\C1;⌀}6 %%%%%%c",
    "<>\\XA\n{\\C1;B}",
    "<>\\X{\\C1;}",
];

/// A session with a dimension that says `text`, and its handle. Its lines are magenta, a colour
/// none of [`BELOW`] uses.
pub(crate) fn dimension_with_magenta_lines(text: &str) -> (Session, Handle) {
    let mut s = Session::new();
    for var in ["DIMCLRD", "DIMCLRE"] {
        s.execute("setvar", &json!({"name": var, "value": 6})).unwrap();
    }
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [40, 0], "at": [20, 10], "text": text})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    (s, h)
}

/// The colour and points of everything `d` draws that isn't magenta, in an order that doesn't
/// depend on which text is drawn first.
pub(crate) fn drawn_text(d: &Drawing) -> Vec<(Rgb, String)> {
    let list = render::build(d, &Space::Model, &render::Options::default());
    let text = list.prims.iter().filter(|p| p.color != Rgb(255, 0, 255));
    let mut text: Vec<_> = text.map(|p| (p.color, format!("{:?}", list.points(p)))).collect();
    text.sort_by(|a, b| (a.0.0, a.0.1, a.0.2, &a.1).cmp(&(b.0.0, b.0.1, b.0.2, &b.1)));
    text
}

/// Drawn from its `*D` block, a dimension's text below the line looks as the dimension draws it:
/// the same characters in the same places and colours.
#[test]
fn block_text_below_the_line_looks_as_the_dimension_draws_it() {
    for text in BELOW {
        let (s, h) = dimension_with_magenta_lines(text);
        let mut d = s.doc().unwrap().clone();
        let live = drawn_text(&d);
        assert!(!live.is_empty(), "{text:?}");
        let e = d.entity(h).unwrap().clone();
        let EntityKind::Dimension(dm) = &e.kind else { panic!("not a dimension: {:?}", e.kind) };
        assert!(d.dimension_picture(dm).is_none(), "drawn live, not from a block");
        let mut block = Block::new("*D1");
        let mut written = Vec::new();
        for e in render::dim_block_entities(&d, dm, &e.common.layer, false) {
            if let EntityKind::MText(m) = &e.kind {
                written.push(m.contents.clone());
            }
            block.entities.push(Entity { handle: d.new_handle(), ..e });
        }
        d.blocks.insert("*D1".into(), Arc::new(block));
        d.model.modify(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = Some("*D1".into());
            }
        });
        assert!(drawn_text(&d) == live, "{text:?}: the block has {written:?}");
    }
}
