//! A text stored with height 0 is drawn at the height of its style, and is scaled as it is seen (#5036).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, entity_bounds};
use serde_json::{Value, json};

/// A drawing read from a DXF with a TEXT, an MTEXT, an ATTDEF and a reference (at scale 2) of a block with a TEXT and an
/// attribute, all of height 0, in a style of height 4; and their handles in that order.
fn drawing() -> (Session, Vec<String>) {
    let mut s = Session::new();
    s.doc_mut().unwrap().text_styles.iter_mut().for_each(|st| st.height = 4.0);
    let mut make = |id: &str, p: Value| s.execute(id, &p).unwrap()["handle"].as_str().unwrap_or_default().to_string();
    let text = make("text", json!({ "at": [10, 20], "text": "Text" }));
    let mtext = make("mtext", json!({ "at": [10, 40], "width": 50, "text": "Multiline" }));
    let attdef = make("attdef", json!({ "tag": "A", "default": "Value", "at": [10, 60] }));
    let inner = [make("text", json!({ "at": [0, 0], "text": "Inside" })), make("attdef", json!({ "tag": "B", "default": "Value", "at": [0, 10] }))];
    make("block", json!({ "name": "B", "base": [0, 0], "handles": inner, "keep": "delete" }));
    let insert = make("insert", json!({ "name": "B", "at": [100, 20], "scale": 2 }));
    let d = s.doc_mut().unwrap();
    let flat = |k: &mut EntityKind| match k {
        EntityKind::Text(t) => t.height = 0.0,
        EntityKind::MText(t) => t.height = 0.0,
        EntityKind::AttDef(a) => a.text.height = 0.0,
        EntityKind::Insert(i) => i.attribs.iter_mut().for_each(|a| a.text.height = 0.0),
        _ => {}
    };
    let all: Vec<_> = d.model.iter().map(|e| e.handle).collect();
    all.iter().for_each(|h| d.modify_entity(*h, |e| flat(&mut e.kind)).unwrap());
    let block = std::sync::Arc::make_mut(d.blocks.get_mut("B").unwrap());
    let all: Vec<_> = block.entities.iter().map(|e| e.handle).collect();
    all.iter().for_each(|h| {
        block.entities.modify(*h, |e| flat(&mut e.kind));
    });
    let read = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    s.open_drawing(read, "heights.dxf", None);
    (s, vec![text, mtext, attdef, insert])
}

fn handle(h: &str) -> Handle {
    Handle::parse_hex(h).unwrap()
}

fn kind(s: &Session, h: &str) -> EntityKind {
    s.doc().unwrap().entity(handle(h)).unwrap().kind.clone()
}

/// The width and height `h` is seen with.
fn size(s: &Session, h: &str) -> (f64, f64) {
    let d = s.doc().unwrap();
    let b = entity_bounds(d, d.entity(handle(h)).unwrap(), 0);
    (b.width(), b.height())
}

fn assert_times(before: (f64, f64), k: f64, after: (f64, f64), what: &str) {
    assert!(before.1 > 1.0, "{what}: {before:?}");
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b;
    assert!(near(after.0, before.0 * k) && near(after.1, before.1 * k), "{what}: {before:?} times {k} is not {after:?}");
}

#[test]
fn a_text_without_a_height_is_scaled_as_it_is_seen() {
    for (id, p, k) in [
        ("scale", json!({ "base": [0, 0], "factor": 3 }), 3.0),
        ("scale", json!({ "base": [0, 0], "factor": 0.5 }), 0.5),
        ("align", json!({ "s1": [0, 0], "d1": [5, 5], "s2": [10, 0], "d2": [25, 5], "scale": true }), 2.0),
    ] {
        let (mut s, hs) = drawing();
        for h in &hs {
            let before = size(&s, h);
            let mut p = p.clone();
            p["handles"] = json!([h]);
            s.execute(id, &p).unwrap();
            assert_times(before, k, size(&s, h), &format!("{id} {p}"));
        }
    }
}

#[test]
fn scaletext_scales_a_text_without_a_height() {
    let (mut s, hs) = drawing();
    for h in &hs[..3] {
        let before = size(&s, h);
        s.execute("scaletext", &json!({ "handles": [h], "factor": 2 })).unwrap();
        assert_times(before, 2.0, size(&s, h), "factor");
    }
    // The height of another such text, drawn at 4, for one now drawn at 8.
    let (mut s, hs) = drawing();
    let before = size(&s, &hs[0]);
    s.execute("scaletext", &json!({ "handles": [hs[0]], "factor": 2 })).unwrap();
    s.execute("scaletext", &json!({ "handles": [hs[0]], "match": hs[2] })).unwrap();
    assert_times(before, 1.0, size(&s, &hs[0]), "match");
}

/// The height an Aligned text was scaled to is saved, not a multiple of the 1e-9 that stands for none.
#[test]
fn a_scaled_aligned_text_is_saved_with_its_height() {
    let text = "0\nTEXT\n5\n50\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n40\n0\n1\nLABEL\n72\n3\n";
    let dxf = format!("0\nSECTION\n2\nENTITIES\n{text}0\nENDSEC\n0\nEOF\n");
    let mut s = Session::new();
    s.open_drawing(cadcraft_io::read_dxf(dxf.as_bytes()).unwrap(), "aligned.dxf", None);
    let height = |d: &cadcraft_engine::doc::Drawing| match &d.entity(handle("50")).unwrap().kind {
        EntityKind::Text(t) => d.text_height(t),
        k => panic!("{k:?}"),
    };
    let before = height(s.doc().unwrap());
    s.execute("scale", &json!({ "handles": ["50"], "base": [0, 0], "factor": 3 })).unwrap();
    let saved = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    assert!((height(&saved) - 3.0 * before).abs() < 1e-6, "{before} times 3 is not {}", height(&saved));
}

/// EXPLODE of a scaled reference leaves its text at the size it had.
#[test]
fn exploding_a_scaled_block_keeps_the_size_of_a_text_without_a_height() {
    let (mut s, hs) = drawing();
    let alone = s.execute("text", &json!({ "at": [0, 200], "text": "Inside" })).unwrap();
    let alone = size(&s, alone["handle"].as_str().unwrap());
    let made = s.execute("explode", &json!({ "handles": [hs[3]] })).unwrap();
    let text = made["handles"].as_array().unwrap().iter().filter_map(Value::as_str).find(|h| matches!(kind(&s, h), EntityKind::Text(_))).unwrap();
    assert_times(alone, 2.0, size(&s, text), "exploded");

    // The items of an associative array are placed by a path of their own.
    let (mut s, hs) = drawing();
    let alone = size(&s, &hs[0]);
    s.execute("arrayrect", &json!({ "handles": [hs[0]], "rows": 1, "cols": 2, "colSpacing": 50 })).unwrap();
    let array = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    s.execute("scale", &json!({ "handles": [array], "base": [0, 0], "factor": 3 })).unwrap();
    let made = s.execute("explode", &json!({ "handles": [array] })).unwrap();
    let pieces = made["handles"].as_array().unwrap();
    assert_eq!(pieces.len(), 2);
    for h in pieces {
        assert_times(alone, 3.0, size(&s, h.as_str().unwrap()), "exploded array");
    }
}

/// The lines of an exploded MTEXT are where they were, not on top of each other.
#[test]
fn exploding_an_mtext_without_a_height_keeps_its_lines_apart() {
    let lines = |stored: f64| {
        let (mut s, hs) = drawing();
        let set = |e: &mut cadcraft_engine::doc::Entity| {
            let EntityKind::MText(t) = &mut e.kind else { panic!("an MTEXT") };
            t.height = stored;
            t.contents = "One\\PTwo".into();
        };
        s.doc_mut().unwrap().modify_entity(handle(&hs[1]), set).unwrap();
        let made = s.execute("explode", &json!({ "handles": [hs[1]] })).unwrap();
        let texts: Vec<_> = made["handles"].as_array().unwrap().iter().map(|h| kind(&s, h.as_str().unwrap())).collect();
        assert_eq!(texts.len(), 2);
        texts
    };
    // The style's height is 4.
    assert_eq!(lines(0.0), lines(4.0));
}

/// Moved, turned, mirrored or scaled by 1, the text keeps having no height of its own, and a save writes what was read.
#[test]
fn a_text_that_is_not_scaled_stays_without_a_height() {
    let (mut s, hs) = drawing();
    let heights = |s: &Session| -> Vec<String> {
        let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
        let read = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        hs.iter()
            .map(|h| match &read.entity(handle(h)).unwrap().kind {
                EntityKind::Text(t) => t.height.to_string(),
                EntityKind::MText(t) => t.height.to_string(),
                EntityKind::AttDef(a) => a.text.height.to_string(),
                EntityKind::Insert(i) => i.attribs[0].text.height.to_string(),
                k => panic!("{k:?}"),
            })
            .collect()
    };
    let before = heights(&s);
    s.execute("move", &json!({ "handles": hs, "delta": [3, 4] })).unwrap();
    for angle in 1..90 {
        s.execute("rotate", &json!({ "handles": hs, "base": [1, 2], "angle": angle })).unwrap();
    }
    s.execute("mirror", &json!({ "handles": hs, "p1": [0, 0], "p2": [1, 3], "erase": true })).unwrap();
    s.execute("scale", &json!({ "handles": hs, "base": [0, 0], "factor": 1 })).unwrap();
    s.execute("scaletext", &json!({ "handles": hs, "factor": 1 })).unwrap();
    assert_eq!(heights(&s), before);
}
