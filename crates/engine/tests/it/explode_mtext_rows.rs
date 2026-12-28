//! EXPLODE of an MTEXT leaves its lines where they were drawn.

use cadcraft_engine::doc::{EntityKind, MText};
use cadcraft_engine::geom::{Bounds2, Vec3};
use cadcraft_engine::{Session, render};
use serde_json::json;

/// The box around what the texts of the drawing draw.
fn ink(s: &Session) -> Bounds2 {
    let d = s.doc().unwrap();
    let strokes = d.model.iter().flat_map(|e| match &e.kind {
        EntityKind::MText(t) => render::layout_mtext_entity(d, t).strokes,
        EntityKind::Text(t) => render::place_text_entity(d, t, &t.value).0.outlines(),
        k => panic!("{k:?}"),
    });
    Bounds2::from_points(strokes.flatten())
}

/// For every attachment point, turned, wrapped to a width, with a line spacing, a paragraph
/// alignment, and a style that narrows the letters.
#[test]
fn an_exploded_mtext_keeps_its_lines_in_place() {
    for contents in ["HH\\PHHHH", "HHH HHH HHH HHH", "\\pxqc;HH\\PHHHH", "\tH\\PHH"] {
        for attach in 1..=9 {
            let mut s = Session::new();
            s.execute("style", &json!({ "name": "NARROW", "widthFactor": 0.7 })).unwrap();
            let t = MText {
                insert: Vec3::new(20.0, 30.0, 25.0),
                height: 3.0,
                width: 20.0,
                attach,
                rotation: 0.4,
                style: "NARROW".into(),
                contents: contents.into(),
                line_spacing: 1.5,
                line_spacing_exact: false,
                columns: None,
                background: None,
            };
            let h = s.add_entity(EntityKind::MText(t)).unwrap();
            let before = ink(&s);
            s.execute("explode", &json!({ "handles": [h.hex()] })).unwrap();
            let after = ink(&s);
            assert!(before.min.dist(after.min) < 1e-6 && before.max.dist(after.max) < 1e-6, "{contents} {attach}: {before:?} {after:?}");
            assert!(s.doc().unwrap().model.len() > 1, "{contents}: one row for all lines");
        }
    }
}

/// The values of the TEXTs an MTEXT with these contents explodes into, sorted.
fn exploded(contents: &str) -> Vec<String> {
    let mut s = Session::new();
    let h = s.execute("mtext", &json!({ "at": [0, 0], "text": contents, "height": 1 })).unwrap()["handle"].clone();
    s.execute("explode", &json!({ "handles": [h] })).unwrap();
    let texts = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.value.clone()) } else { None });
    let mut values: Vec<_> = texts.collect();
    values.sort_unstable();
    values
}

/// The TEXTs keep every space typed inside a line and at its start, in the plain layout and in the
/// one for paragraph codes.
#[test]
fn an_exploded_mtext_keeps_its_typed_spaces() {
    for codes in ["", "\\pxql;"] {
        assert_eq!(exploded(&format!("{codes}TEL:     123\\P   note")), ["   note", "TEL:     123"], "{codes}");
    }
}

/// A whole number stays apart from its stacked fraction, and a stack with nothing below leaves no
/// slash, in both layouts.
#[test]
fn an_exploded_mtext_reads_its_stacks_as_typed() {
    for codes in ["", "\\pxql;"] {
        for (typed, text) in [("1'-6\\S1/2;\"", "1'-6 1/2\""), ("m\\S2^;", "m2"), ("H\\S7/8;", "H7/8")] {
            assert_eq!(exploded(&format!("{codes}{typed}")), [text], "{codes}{typed}");
        }
    }
}

/// A layout reads a limited number of words and spaces: an MTEXT with more stays whole.
#[test]
fn an_mtext_past_the_limit_of_a_layout_is_not_exploded() {
    for codes in ["", "\\pxql;"] {
        let mut s = Session::new();
        let contents = format!("{codes}first{}last", " ".repeat(200_001));
        let h = s.execute("mtext", &json!({ "at": [0, 0], "text": contents, "height": 1 })).unwrap()["handle"].clone();
        s.execute("explode", &json!({ "handles": [h] })).unwrap();
        assert!(s.log.iter().any(|l| l.contains("can't be exploded")), "{codes}: {:?}", s.log.len());
        let d = s.doc().unwrap();
        let kinds: Vec<_> = d.model.iter().map(|e| &e.kind).collect();
        assert!(matches!(kinds[..], [EntityKind::MText(m)] if m.contents == contents), "{codes}: {} objects", kinds.len());
    }
}
