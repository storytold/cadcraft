//! EXPLODE turns a dimension's text into MTEXT that looks like the text that was drawn: the
//! dimension's overrides and DIMSCALE (0 = the drawing's) set its height, and aligned text keeps
//! its angle (issue #367).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, MText};
use serde_json::{Value, json};

use crate::dim_block_text_below::{BELOW, dimension_with_magenta_lines, drawn_text};

/// Draw a vertical dimension after `setup`, explode it, and return (drawn text height, drawn
/// text angle, the exploded MTEXT).
fn explode_vertical(setup: &[(&str, Value)]) -> (f64, f64, MText) {
    let mut s = Session::new();
    for (cmd, p) in setup {
        s.execute(cmd, p).unwrap();
    }
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [0, 30], "at": [5, 15]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let drawn = match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Dimension(dm) => cadcraft_engine::render::dimension_in(s.doc().unwrap(), dm),
        k => panic!("not a dimension: {k:?}"),
    };
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    let mut texts = s.doc().unwrap().model.iter().filter_map(|e| match &e.kind {
        EntityKind::MText(m) => Some(m.clone()),
        _ => None,
    });
    let m = texts.next().expect("the exploded dimension has its text");
    assert!(texts.next().is_none());
    (drawn.text_height, drawn.text_angle, m)
}

#[test]
fn exploded_dimension_text_matches_the_drawn_text() {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // SETVAR DIMSCALE is an override on the dimension: 10 × DIMTXT 0.18.
    let (h, _, m) = explode_vertical(&[("setvar", json!({"name": "DIMSCALE", "value": 10}))]);
    assert!(near(h, 1.8) && near(m.height, h), "drawn {h}, exploded {}", m.height);
    // A style DIMSCALE of 0 draws at scale 1 in model space; the text must not shrink to ~0.
    let (h, _, m) = explode_vertical(&[("dimstyle", json!({"name": "Standard", "DIMSCALE": 0}))]);
    assert!(near(h, 0.18) && near(m.height, h), "drawn {h}, exploded {}", m.height);
    // Aligned text (DIMTIH off) on a vertical dimension is drawn at 90° and stays there.
    let (_, a, m) = explode_vertical(&[("dimstyle", json!({"name": "Standard", "DIMTIH": 0}))]);
    assert!(near(a, std::f64::consts::FRAC_PI_2) && near(m.rotation, a), "drawn {a}, exploded {}", m.rotation);
    assert_eq!(m.contents, "30.0000");
}

/// Draw a dimension whose text has a part after `\X`, explode it, and return each MTEXT's
/// contents with its distance from the dimension line through `a` and `b` (positive on the left
/// of `a` to `b`).
fn explode_with_text_below(cmd: &str, mut p: Value, text: &str, [a, b]: [[f64; 2]; 2]) -> Vec<(String, f64)> {
    let mut s = Session::new();
    p["text"] = json!(text);
    let r = s.execute(cmd, &p).unwrap();
    s.execute("explode", &json!({"handles": [r["handle"]]})).unwrap();
    let along = [b[0] - a[0], b[1] - a[1]];
    let len = along[0].hypot(along[1]);
    let texts = s.doc().unwrap().model.iter().filter_map(|e| match &e.kind {
        EntityKind::MText(m) => Some((m.contents.clone(), (along[0] * (m.insert.y - a[1]) - along[1] * (m.insert.x - a[0])) / len)),
        _ => None,
    });
    texts.collect()
}

/// The part of a dimension's text after `\X` is drawn below the dimension line; EXPLODE keeps
/// it, as an MTEXT of its own on the other side of the line from the rest (issue #4861).
#[test]
fn exploded_dimension_keeps_the_text_below_the_line() {
    let linear = json!({"p1": [0, 0], "p2": [40, 0], "at": [20, 10]});
    let aligned = json!({"p1": [0, 0], "p2": [30, 40], "at": [0, 25]});
    // The aligned dimension's line is parallel to its points, through `at`.
    let cases = [
        ("dimlinear", linear, "<>\\X(REF)", "(REF)", [[0.0, 10.0], [40.0, 10.0]]),
        ("dimaligned", aligned, "30 MIN.\\X50 MAX.", "50 MAX.", [[0.0, 25.0], [30.0, 65.0]]),
    ];
    for (cmd, p, text, below, line) in cases {
        let texts = explode_with_text_below(cmd, p, text, line);
        let [(above_text, above_side), (below_text, below_side)] = texts.as_slice() else {
            panic!("{cmd}: the text above and the text below, got {texts:?}");
        };
        assert!(below_text == below && !above_text.contains(below), "{cmd}: {texts:?}");
        assert!(above_side * below_side < 0.0, "{cmd}: one on each side of the dimension line, {texts:?}");
    }
}

/// Draw a dimension with `text`, explode it, and return the text drawn below the line with the
/// contents of the MTEXT EXPLODE makes of it.
fn drawn_and_exploded_below(text: &str) -> (String, String) {
    let mut s = Session::new();
    let p = json!({"p1": [0, 0], "p2": [40, 0], "at": [20, 10], "text": text});
    let r = s.execute("dimlinear", &p).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let drawn = match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Dimension(dm) => cadcraft_engine::render::dimension_in(s.doc().unwrap(), dm),
        k => panic!("not a dimension: {k:?}"),
    };
    let (below, _) = drawn.below.expect("the dimension has text below its line");
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    let texts = s.doc().unwrap().model.iter().filter_map(|e| match &e.kind {
        EntityKind::MText(m) => Some(m.contents.clone()),
        _ => None,
    });
    (below, texts.last().expect("the MTEXT of the part below"))
}

/// Braces and a backslash in the part below the line are text, and stay text in its MTEXT, and a
/// second line stays one: read back, the MTEXT says what the dimension draws below its line.
#[test]
fn exploded_text_below_the_line_keeps_its_braces_and_backslashes() {
    let (below, exploded) = drawn_and_exploded_below("<>\\X\\{REF\\} A\\\\B\\PC");
    assert!(below.contains('{') && below.contains('}') && below.contains('\\') && below.contains('\n'), "drawn below the line: {below:?}");
    assert_eq!(cadcraft_engine::fonts::plain_mtext(&exploded), below, "the MTEXT {exploded:?}");
}

/// Percent signs drawn below the line are text too: the MTEXT, drawn with its `%%` codes
/// read, must not turn a drawn `%%c` into a diameter sign.
#[test]
fn exploded_text_below_the_line_keeps_its_percent_signs() {
    let (below, exploded) = drawn_and_exploded_below("<>\\X%%%%%%c6");
    assert!(below.contains("%%c"), "drawn below the line: {below:?}");
    let plain = cadcraft_engine::fonts::plain_mtext(&exploded);
    let drawn: String = cadcraft_engine::fonts::decode_controls(&plain).into_iter().map(|(c, ..)| c).collect();
    assert_eq!(drawn, below, "the MTEXT {exploded:?}");
}

/// EXPLODE leaves the text below the line looking as the dimension drew it: the same characters in
/// the same places and colours.
#[test]
fn exploded_text_below_the_line_looks_as_the_dimension_drew_it() {
    for text in BELOW {
        let (mut s, h) = dimension_with_magenta_lines(text);
        let live = drawn_text(s.doc().unwrap());
        assert!(!live.is_empty(), "{text:?}");
        s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.entity(h).is_none(), "{text:?}: exploded");
        let contents: Vec<_> = d.model.iter().filter_map(|e| if let EntityKind::MText(m) = &e.kind { Some(&m.contents) } else { None }).collect();
        assert!(drawn_text(d) == live, "{text:?}: exploded to {contents:?}");
    }
}
