//! A dimension's `*D` block, the picture of the dimension a file carries, holds the text below
//! the dimension line (after `\X`) as the text that is drawn: its braces and backslashes are
//! characters, not MTEXT formatting.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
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
