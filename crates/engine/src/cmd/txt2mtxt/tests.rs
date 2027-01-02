use cadcraft_doc::{EntityKind, MText};
use serde_json::json;

use crate::Session;

/// Three TEXT lines made out of order: "B" lowest, "A" highest. The highest is on layer TOP with
/// height 2.5, the others on layer 0 with height 1, so the first text's properties are told apart.
fn three_lines(s: &mut Session) -> Vec<String> {
    s.execute("layer.new", &json!({"name": "TOP"})).unwrap();
    let h = |r: serde_json::Value| r["handle"].as_str().unwrap().to_string();
    let b = h(s.execute("text", &json!({"at": [0, 0], "text": "B", "height": 1})).unwrap());
    s.execute("layer.current", &json!({"name": "TOP"})).unwrap();
    let a = h(s.execute("text", &json!({"at": [2, 10], "text": "A", "height": 2.5})).unwrap());
    s.execute("layer.current", &json!({"name": "0"})).unwrap();
    let c = h(s.execute("text", &json!({"at": [1, 5], "text": "C{1}", "height": 1})).unwrap());
    vec![b, a, c]
}

fn handles(hs: &[String]) -> Vec<cadcraft_doc::Handle> {
    hs.iter().map(|h| cadcraft_doc::Handle::parse_hex(h).unwrap()).collect()
}

fn mtexts(s: &Session) -> Vec<(String, MText)> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::MText(m) => Some((e.common.layer.clone(), m.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn combines_texts_top_down_into_one_mtext_with_the_first_ones_properties() {
    let mut s = Session::new();
    let hs = three_lines(&mut s);
    let r = s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.model.len(), 1, "the three texts became one object");
    let ms = mtexts(&s);
    let [(layer, m)] = &ms[..] else { panic!("one MTEXT: {ms:?}") };
    // Highest first whatever the selection order; braces are literal characters; lines of
    // another height than the first keep theirs.
    assert_eq!(m.contents, "A\\P{\\H1;C\\{1\\}}\\P{\\H1;B}");
    assert_eq!((layer.as_str(), m.height, m.attach, m.width), ("TOP", 2.5, 1, 0.0));
    // Top left of the texts: the leftmost start point, the top of the highest text.
    assert_eq!((m.insert.x, m.insert.y), (0.0, 12.5));
    assert_eq!(r["handles"], json!([hs[1]]), "the highest text's object holds the MTEXT");

    s.undo().unwrap();
    let kinds: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.type_name()).collect();
    assert_eq!(kinds, ["Text", "Text", "Text"], "one undo step brings the three texts back");
}

/// The MTEXT is in the plane of the texts, which can be above the drawing's XY plane.
#[test]
fn the_mtext_keeps_the_elevation_of_the_texts() {
    for (combine, count) in [(true, 1), (false, 3)] {
        let mut s = Session::new();
        let hs = three_lines(&mut s);
        for h in handles(&hs) {
            let raise = |e: &mut cadcraft_doc::Entity| {
                let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
                t.insert.z = 7.0;
            };
            s.doc_mut().unwrap().modify_entity(h, raise).unwrap();
        }
        s.execute("txt2mtxt", &json!({"handles": hs, "combine": combine})).unwrap();
        let z: Vec<_> = mtexts(&s).iter().map(|(_, m)| m.insert.z).collect();
        assert_eq!(z, vec![7.0; count], "combine: {combine}");
    }
}

/// Justified text is placed by its alignment point; its start point, which a file can leave at the
/// origin, does not count. Fit text is placed by its start point.
#[test]
fn the_mtext_of_justified_text_is_at_the_elevation_of_its_alignment_point() {
    use cadcraft_doc::HAlign;
    for (halign, expected) in [(HAlign::Center, 25.0), (HAlign::Fit, 0.0)] {
        for (combine, count) in [(true, 1), (false, 3)] {
            let mut s = Session::new();
            let hs = three_lines(&mut s);
            for h in handles(&hs) {
                let justify = |e: &mut cadcraft_doc::Entity| {
                    let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
                    t.halign = halign;
                    t.align_pt = Some(t.insert.xy().to3(25.0));
                };
                s.doc_mut().unwrap().modify_entity(h, justify).unwrap();
            }
            s.execute("txt2mtxt", &json!({"handles": hs, "combine": combine})).unwrap();
            let z: Vec<_> = mtexts(&s).iter().map(|(_, m)| m.insert.z).collect();
            assert_eq!(z, vec![expected; count], "{halign:?}, combine: {combine}");
        }
    }
}

/// The lines run top down by where the texts are drawn: a file can leave the start points of
/// justified texts at the origin.
#[test]
fn justified_texts_are_combined_from_the_top_down() {
    let mut s = Session::new();
    let mut hs = Vec::new();
    for (y, text) in [(0, "low"), (5, "middle"), (10, "high")] {
        hs.push(s.execute("text", &json!({"at": [0, y], "text": text, "height": 1})).unwrap()["handle"].as_str().unwrap().to_string());
    }
    for h in handles(&hs) {
        let justify = |e: &mut cadcraft_doc::Entity| {
            let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
            t.halign = cadcraft_doc::HAlign::Center;
            t.align_pt = Some(std::mem::take(&mut t.insert));
        };
        s.doc_mut().unwrap().modify_entity(h, justify).unwrap();
    }
    s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
    assert_eq!(mtexts(&s)[0].1.contents, "high\\Pmiddle\\Plow");
}

/// Texts on one baseline read left to right however each is justified.
#[test]
fn texts_justified_differently_on_one_line_are_combined_left_to_right() {
    let mut s = Session::new();
    let mut hs = Vec::new();
    for (x, text) in [(40, "four"), (0, "one"), (30, "three"), (15, "two")] {
        hs.push(s.execute("text", &json!({"at": [x, 0.1], "text": text, "height": 0.7})).unwrap()["handle"].as_str().unwrap().to_string());
    }
    // Justified again where they are drawn, so all stay on the one baseline.
    for (h, to) in hs.iter().zip(["TR", "TL", "Center", "Left"]) {
        s.execute("justifytext", &json!({"handles": [h], "justify": to})).unwrap();
    }
    s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
    assert_eq!(mtexts(&s)[0].1.contents, "one\\Ptwo\\Pthree\\Pfour");
}

/// Texts beside each other read left to right, though their letters or their fonts put the
/// baselines a little apart: Middle text is centred on its own letters, with or without tails.
#[test]
fn texts_beside_each_other_are_one_line_when_their_baselines_differ() {
    use cadcraft_doc::{HAlign, VAlign};
    let cases = [
        ("middle", [("Room", HAlign::Middle, VAlign::Baseline, 0.0), ("gym", HAlign::Middle, VAlign::Baseline, 0.0)]),
        ("another font", [("one", HAlign::Left, VAlign::Baseline, 0.0), ("two", HAlign::Left, VAlign::Bottom, -0.3)]),
    ];
    for (what, texts) in cases {
        let mut s = Session::new();
        let mut hs = Vec::new();
        for (x, (text, halign, valign, dy)) in [0.0, 10.0].into_iter().zip(texts) {
            let r = s.execute("text", &json!({"at": [x, dy], "text": text, "height": 1})).unwrap();
            let h = r["handle"].as_str().unwrap().to_string();
            let justify = |e: &mut cadcraft_doc::Entity| {
                let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
                (t.halign, t.valign, t.align_pt) = (halign, valign, Some(t.insert));
            };
            s.doc_mut().unwrap().modify_entity(handles(std::slice::from_ref(&h))[0], justify).unwrap();
            hs.push(h);
        }
        s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
        let want = texts.map(|(text, ..)| text).join("\\P");
        assert_eq!(mtexts(&s)[0].1.contents, want, "{what}");
    }
}

/// A tall text beside two lines reads with the first of them, and does not mix the two.
#[test]
fn a_tall_text_beside_two_lines_keeps_their_order() {
    let mut s = Session::new();
    let mut hs = Vec::new();
    for (x, y, text, height) in [(0.0, 0.0, "A", 5), (10.0, 1.8, "one", 1), (9.0, 0.2, "two", 1)] {
        hs.push(s.execute("text", &json!({"at": [x, y], "text": text, "height": height})).unwrap()["handle"].clone());
    }
    s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
    assert_eq!(mtexts(&s)[0].1.contents, "A\\P{\\H1;one}\\P{\\H1;two}");
}

/// Lines of turned text read in their own order, at any angle.
#[test]
fn turned_texts_are_combined_in_the_order_they_read() {
    for degrees in [0.0_f64, 45.0, 90.0, 180.0, 270.0, 280.0] {
        let mut s = Session::new();
        let mut hs = Vec::new();
        for (x, y, text) in [(4.0, -1.5, "three"), (4.0, 0.0, "two"), (0.0, 0.0, "one"), (0.0, -3.0, "four")] {
            let at = cadcraft_geom::Vec2::new(x, y).rotate(degrees.to_radians());
            hs.push(s.execute("text", &json!({"at": [at.x, at.y], "text": text, "height": 1, "rotation": degrees})).unwrap()["handle"].clone());
        }
        s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
        assert_eq!(mtexts(&s)[0].1.contents, "one\\Ptwo\\Pthree\\Pfour", "{degrees}");
    }
}

/// Aligned and Fit text is ordered by the height and the direction it is drawn with between its two
/// points, not by the ones stored beside them.
#[test]
fn texts_between_two_points_are_ordered_as_they_are_drawn() {
    use cadcraft_doc::HAlign::{Aligned, Fit};
    // Alignment, stored height and rotation, and the start of each baseline.
    let cases = [
        (Aligned, 10.0, 0.0, [(10.0, 3.0), (0.0, 0.0)]),
        (Aligned, 1.0, std::f64::consts::PI, [(0.0, 10.0), (0.0, 0.0)]),
        (Fit, 1.0, std::f64::consts::PI, [(0.0, 10.0), (0.0, 0.0)]),
        (Fit, 1.0, std::f64::consts::PI, [(0.0, 0.0), (10.0, 0.0)]),
    ];
    for (halign, height, rotation, starts) in cases {
        for reversed in [false, true] {
            let mut s = Session::new();
            let mut hs = Vec::new();
            for ((x, y), text) in starts.into_iter().zip(["ONE", "TWO"]) {
                let r = s.execute("text", &json!({"at": [x, y], "text": text, "height": height})).unwrap();
                hs.push(r["handle"].as_str().unwrap().to_string());
            }
            for h in handles(&hs) {
                let fit = |e: &mut cadcraft_doc::Entity| {
                    let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
                    let end = t.insert.xy() + cadcraft_geom::Vec2::new(3.0, 0.0);
                    (t.halign, t.rotation, t.align_pt) = (halign, rotation, Some(end.to3(0.0)));
                };
                s.doc_mut().unwrap().modify_entity(h, fit).unwrap();
            }
            if reversed {
                hs.reverse();
            }
            s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
            let got = &mtexts(&s)[0].1.contents;
            assert!(mtexts(&s)[0].1.rotation.abs() < 1e-9);
            let (one, two) = (got.find("ONE"), got.find("TWO"));
            assert!(one.is_some() && one < two, "{halign:?} {starts:?}, reversed {reversed}: {got}");
        }
    }
}

/// The order does not depend on the order of selection, also for texts with their middles level,
/// turned a hair apart or in one place.
#[test]
fn the_order_from_the_top_down_does_not_depend_on_the_selection() {
    let quarter = 90.0;
    let hair = 4e-5;
    let level = [(10.0, 4.5, 1.0, 0.0), (0.0, -2.0, 10.0, 0.0), (20.0, 2.5, 1.0, 0.0)];
    let turned = [(0.0, 0.0, 1.0, quarter), (0.0, 10.0, 1.0, quarter - hair), (0.0, 20.0, 1.0, quarter + hair)];
    let same = [(0.0, 0.0, 1.0, 0.0); 3];
    for texts in [level, turned, same] {
        let orders = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]].map(|order| {
            let mut s = Session::new();
            let hs: Vec<_> = texts
                .iter()
                .zip(["one", "two", "three"])
                .map(|((x, y, height, rotation), text)| {
                    let r = s.execute("text", &json!({"at": [x, y], "text": text, "height": height, "rotation": rotation}));
                    r.unwrap()["handle"].clone()
                })
                .collect();
            s.execute("txt2mtxt", &json!({"handles": order.map(|i: usize| hs[i].clone())})).unwrap();
            mtexts(&s)[0].1.contents.clone()
        });
        assert!(orders.iter().all(|o| *o == orders[0]), "{orders:?}");
    }
}

/// Among texts turned differently, one turned upside down is drawn below its baseline: a text above
/// that baseline comes first.
#[test]
fn a_text_above_an_upside_down_one_comes_first() {
    let mut s = Session::new();
    let hs: Vec<_> = [([0.0, 0.0], "upside", 3.0, 180.0), ([10.0, 1.2], "upper", 0.1, 0.0)]
        .iter()
        .map(|(at, text, height, rotation)| {
            let r = s.execute("text", &json!({"at": at, "text": text, "height": height, "rotation": rotation}));
            r.unwrap()["handle"].clone()
        })
        .collect();
    s.execute("txt2mtxt", &json!({"handles": hs})).unwrap();
    let got = &mtexts(&s)[0].1.contents;
    let (upper, upside) = (got.find("upper"), got.find("upside"));
    assert!(upper.is_some() && upper < upside, "{got}");
}

#[test]
fn wide_mtext_sorts_by_the_start_of_its_first_line() {
    for (justify, at, contents) in [("BC", 15, "ab"), ("BR", 15, "ab"), ("BL", 0, "\\pqc;ab"), ("BL", 0, "\\pqr;ab"), ("BL", 0, "\\pxl10;ab")] {
        let mut s = Session::new();
        let m = s.execute("mtext", &json!({"at": [at, 9], "width": 30, "height": 1, "justify": justify, "text": contents})).unwrap();
        let x = s.execute("text", &json!({"at": [5, 9], "height": 1, "text": "x"})).unwrap();
        s.execute("txt2mtxt", &json!({"handles": [m["handle"], x["handle"]]})).unwrap();
        assert_eq!(mtexts(&s)[0].1.contents, format!("x\\P{contents}"), "{justify} {contents}");
    }
}

/// An MTEXT is ordered by its first line, whichever corner it is attached by.
#[test]
fn an_mtext_is_on_the_line_of_the_text_beside_its_first_line() {
    for attach in ["TL", "BL"] {
        let mut s = Session::new();
        let h = |r: serde_json::Value| r["handle"].as_str().unwrap().to_string();
        let one = h(s.execute("text", &json!({"at": [0, 9], "text": "one", "height": 1})).unwrap());
        let two = h(s.execute("mtext", &json!({"at": [20, 10], "text": "two\\Pthree", "height": 1})).unwrap());
        let low = h(s.execute("text", &json!({"at": [0, 5], "text": "low", "height": 1})).unwrap());
        s.execute("justifytext", &json!({"handles": [one], "justify": "TL"})).unwrap();
        s.execute("justifytext", &json!({"handles": [two], "justify": attach})).unwrap();
        s.execute("txt2mtxt", &json!({"handles": [low, two, one]})).unwrap();
        assert_eq!(mtexts(&s)[0].1.contents, "one\\Ptwo\\Pthree\\Plow", "{attach}");
    }
}

/// The first line of an MTEXT is as high as its own height codes make it: a text below that line
/// is not beside it.
#[test]
fn an_mtext_whose_first_line_has_its_own_height_is_ordered_by_that_line() {
    for attach in ["TL", "BL"] {
        let mut s = Session::new();
        let h = |r: serde_json::Value| r["handle"].as_str().unwrap().to_string();
        let small = h(s.execute("mtext", &json!({"at": [20, 10], "text": "{\\H1;M}", "height": 4})).unwrap());
        let low = h(s.execute("text", &json!({"at": [0, 7], "text": "low", "height": 1})).unwrap());
        s.execute("justifytext", &json!({"handles": [small], "justify": attach})).unwrap();
        s.execute("txt2mtxt", &json!({"handles": [low, small]})).unwrap();
        let got = &mtexts(&s)[0].1.contents;
        let (m, low) = (got.find('M'), got.find("low"));
        assert!(m.is_some() && m < low, "{attach}: {got}");
    }
}

/// A text stored without a height is drawn at the height of its style, which places its line.
#[test]
fn a_text_without_a_height_is_ordered_by_where_it_is_drawn() {
    let mut s = Session::new();
    let mut add = |params: serde_json::Value| s.execute("text", &params).unwrap()["handle"].as_str().unwrap().to_string();
    let hung = add(json!({"at": [0, 10], "text": "hung", "height": 1}));
    let above = add(json!({"at": [0, 9.5], "text": "above", "height": 1}));
    let hang = |e: &mut cadcraft_doc::Entity| {
        let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
        (t.valign, t.align_pt, t.height) = (cadcraft_doc::VAlign::Top, Some(t.insert), 1e-9);
    };
    let h = handles(std::slice::from_ref(&hung))[0];
    s.execute("style", &json!({"name": "Standard", "height": 2.5})).unwrap();
    s.doc_mut().unwrap().modify_entity(h, hang).unwrap();
    s.execute("txt2mtxt", &json!({"handles": [hung, above]})).unwrap();
    assert!(mtexts(&s)[0].1.contents.starts_with("above"), "{}", mtexts(&s)[0].1.contents);
}

/// A text stored without a height keeps the height it is drawn at, first or not, and counts in the
/// width of the wrapped text.
#[test]
fn a_text_without_a_height_keeps_its_drawn_height() {
    for none in [0, 1] {
        let mut s = Session::new();
        s.execute("style", &json!({"name": "TALL", "height": 4})).unwrap();
        let mut hs = Vec::new();
        for y in [10, 0] {
            hs.push(s.execute("text", &json!({"at": [0, y], "text": "TEXT", "height": 1})).unwrap()["handle"].as_str().unwrap().to_string());
        }
        let clear = |e: &mut cadcraft_doc::Entity| {
            let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
            (t.height, t.style) = (1e-9, "TALL".into());
        };
        s.doc_mut().unwrap().modify_entity(handles(&hs)[none], clear).unwrap();
        s.execute("txt2mtxt", &json!({"handles": hs, "wrap": true})).unwrap();
        let m = &mtexts(&s)[0].1;
        let want = [(4.0, "TEXT {\\H1;TEXT}"), (1.0, "TEXT {\\H4;TEXT}")][none];
        assert_eq!((m.height, m.contents.as_str()), want);
        assert!(m.width > 4.0, "{}", m.width);
    }
}

#[test]
fn selection_order_wrap_and_one_mtext_per_text() {
    let mut s = Session::new();
    let hs = three_lines(&mut s);
    s.execute("txt2mtxt", &json!({"handles": hs, "sort": "selection", "wrap": true})).unwrap();
    let ms = mtexts(&s);
    let [(layer, m)] = &ms[..] else { panic!("one MTEXT: {ms:?}") };
    assert_eq!(m.contents, "B {\\H2.5;A} C\\{1\\}", "selection order, one wrapped paragraph");
    assert_eq!((layer.as_str(), m.height), ("0", 1.0), "the first selected text's properties");
    assert!(m.width > 0.0, "word wrap gives the MTEXT a width");
    s.undo().unwrap();

    s.execute("txt2mtxt", &json!({"handles": hs, "combine": false})).unwrap();
    let ms = mtexts(&s);
    assert_eq!(ms.len(), 3, "one MTEXT per TEXT: {ms:?}");
    let a = ms.iter().find(|(_, m)| m.contents == "A").unwrap();
    // A baseline-left TEXT is attached bottom left at its start point, keeping layer and height.
    assert_eq!((a.0.as_str(), a.1.height, a.1.attach, a.1.insert.x, a.1.insert.y), ("TOP", 2.5, 7, 2.0, 10.0));
    assert_eq!(s.doc().unwrap().model.len(), 3);
}

#[test]
fn command_line_settings_and_locked_layers() {
    let mut s = Session::new();
    let hs = three_lines(&mut s);
    let steps = s.state().unwrap().undo.len();
    s.start("txt2mtxt").unwrap();
    assert!(s.prompt_text().contains("Select objects or [SEttings]"), "{}", s.prompt_text());
    s.cmdline("se").unwrap();
    assert!(s.prompt_text().contains("Combine text into a single MTEXT? [Yes/No] <Yes>"), "{}", s.prompt_text());
    s.cmdline("n").unwrap();
    assert!(s.prompt_text().contains("Select objects"), "sorting and wrapping are skipped: {}", s.prompt_text());
    s.input(crate::Input::Pick(handles(&hs))).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(mtexts(&s).len(), 3);
    assert_eq!(s.state().unwrap().undo.len(), steps + 1, "one undo step");
    s.undo().unwrap();

    // The setting is remembered; a text on a locked layer is left alone.
    s.execute("layer.set", &json!({"name": "TOP", "locked": true})).unwrap();
    s.start("txt2mtxt").unwrap();
    s.cmdline("se").unwrap();
    assert!(s.prompt_text().contains("<No>"), "{}", s.prompt_text());
    s.cmdline("y").unwrap();
    assert!(s.prompt_text().contains("Sort text top-down? [Yes/No] <Yes>"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("Word-wrap text? [Yes/No] <No>"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    s.input(crate::Input::Pick(handles(&hs))).unwrap();
    s.cmdline("").unwrap();
    let ms = mtexts(&s);
    let [(_, m)] = &ms[..] else { panic!("one MTEXT: {ms:?}") };
    assert_eq!(m.contents, "C\\{1\\}\\PB");
    assert_eq!(s.doc().unwrap().model.len(), 2, "the locked text stays a TEXT");

    let n = s.doc().unwrap().model.len();
    for p in [json!({"handles": []}), json!({"handles": [hs[1]]}), json!({"handles": hs, "sort": "sideways"})] {
        assert!(s.execute("txt2mtxt", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc().unwrap().model.len(), n);
}

/// The vertical extent of each group of strokes that overlap vertically: one per line of
/// capitals, top line first.
fn line_extents(strokes: &[Vec<cadcraft_geom::Vec2>]) -> Vec<f64> {
    let mut spans: Vec<(f64, f64)> = strokes
        .iter()
        .filter(|st| !st.is_empty())
        .map(|st| st.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.y), hi.max(p.y))))
        .collect();
    spans.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut lines: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in spans {
        match lines.last_mut() {
            Some(l) if hi >= l.0 => l.0 = l.0.min(lo),
            _ => lines.push((lo, hi)),
        }
    }
    lines.iter().map(|(lo, hi)| hi - lo).collect()
}

#[test]
fn combined_lines_keep_their_own_heights() {
    let mut s = Session::new();
    for (y, t, h) in [(0, "LOW", 3.5), (20, "TOP", 5.0), (10, "MID", 3.5)] {
        s.execute("text", &json!({"at": [0, y], "text": t, "height": h})).unwrap();
    }
    s.execute("txt2mtxt", &json!({"handles": s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect::<Vec<_>>()})).unwrap();
    let ms = mtexts(&s);
    let [(_, m)] = &ms[..] else { panic!("one MTEXT: {ms:?}") };
    assert_eq!((m.height, m.contents.as_str()), (5.0, "TOP\\P{\\H3.5;MID}\\P{\\H3.5;LOW}"));
    // Drawn, each line is as tall as the TEXT it came from.
    let drawn = |c: &str, h: f64| cadcraft_fonts::layout_mtext(c, m.insert.xy(), h, 0.0, 1, 0.0, 1.0).strokes;
    let got = line_extents(&drawn(&m.contents, m.height));
    let want: Vec<f64> = [("TOP", 5.0), ("MID", 3.5), ("LOW", 3.5)].iter().flat_map(|(t, h)| line_extents(&drawn(t, *h))).collect();
    assert_eq!(got.len(), 3, "{got:?}");
    for (g, w) in got.iter().zip(&want) {
        assert!((g - w).abs() < 1e-6, "line heights {got:?}, TEXT heights {want:?}");
    }
    assert!(want[1] < want[0] * 0.8, "the fixture's heights differ: {want:?}");
    s.undo().unwrap();

    // One MTEXT per TEXT: each its own height.
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("txt2mtxt", &json!({"handles": hs, "combine": false})).unwrap();
    let mut got: Vec<(String, f64)> = mtexts(&s).into_iter().map(|(_, m)| (m.contents, m.height)).collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, [("LOW".to_string(), 3.5), ("MID".to_string(), 3.5), ("TOP".to_string(), 5.0)]);
}

/// The combined MTEXT's top left is the top of the topmost text's frame, not of the ink its box
/// allows for above the frame or past its sides.
#[test]
fn combining_keeps_the_top_left_of_the_topmost_mtext() {
    for contents in ["A", "{\\Q-20;A}"] {
        let mut s = Session::new();
        let top = MText {
            insert: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0),
            height: 1.0,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: contents.into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        let common = s.current_common();
        let a = s.doc_mut().unwrap().add(&cadcraft_doc::Space::Model, common, EntityKind::MText(top)).unwrap();
        let b = s.execute("text", &json!({"at": [0, -5], "text": "B", "height": 1})).unwrap();
        s.execute("txt2mtxt", &json!({"handles": [a.hex(), b["handle"]]})).unwrap();
        let ms = mtexts(&s);
        let [(_, m)] = &ms[..] else { panic!("one MTEXT: {ms:?}") };
        assert!(m.insert.x.abs() < 1e-9 && m.insert.y.abs() < 1e-9, "{contents}: {:?}", m.insert);
    }
}

#[test]
fn the_drawn_band_decides_which_text_is_above() {
    for (angle, upside, height, y) in [(0, true, 1, 0.4), (240, false, 4, 1.0)] {
        let mut s = Session::new();
        let lower = s.execute("text", &json!({"at":[0,0],"height":height,"rotation":angle,"text":"A"})).unwrap()["handle"].clone();
        let upper = s.execute("text", &json!({"at":[10,y],"height":0.5,"text":"B"})).unwrap()["handle"].clone();
        let h = cadcraft_doc::Handle::parse_hex(lower.as_str().unwrap()).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::Text(t) = &mut e.kind else { panic!("text") };
                t.upside_down = upside;
            })
            .unwrap();
        s.execute("txt2mtxt", &json!({"handles":[lower,upper]})).unwrap();
        assert!(mtexts(&s)[0].1.contents.starts_with("B"));
    }
}

#[test]
fn half_height_overlap_in_a_turned_row_is_inclusive() {
    for angle in [180.0_f64, 37.0] {
        for (dy, first) in [(0.5, "L"), (0.50001, "R")] {
            let mut s = Session::new();
            let at = cadcraft_geom::Vec2::new(10.0, dy).rotate(angle.to_radians());
            let left = s.execute("text", &json!({"at":[0,0],"height":1,"rotation":angle,"text":"L"})).unwrap();
            let right = s.execute("text", &json!({"at":[at.x,at.y],"height":1,"rotation":angle,"text":"R"})).unwrap();
            s.execute("txt2mtxt", &json!({"handles":[right["handle"],left["handle"]]})).unwrap();
            assert!(mtexts(&s)[0].1.contents.starts_with(first), "{angle}: {dy}");
        }
    }
}

#[test]
fn a_height_override_ends_before_the_next_source_text() {
    for wrap in [false, true] {
        let mut s = Session::new();
        s.execute("style", &json!({"name":"Standard","height":1})).unwrap();
        let a = s.execute("text", &json!({"at":[0,5],"height":1,"text":"A"})).unwrap();
        let b = s.execute("mtext", &json!({"at":[0,3],"height":1,"text":"\\H3;B"})).unwrap();
        let c = s.execute("text", &json!({"at":[0,0],"height":1,"text":"C"})).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(b["handle"].as_str().unwrap()).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::MText(m) = &mut e.kind else { panic!("mtext") };
                m.height = 1e-9;
            })
            .unwrap();
        s.execute("txt2mtxt", &json!({"handles":[a["handle"],b["handle"],c["handle"]],"sort":"selection","wrap":wrap})).unwrap();
        let m = &mtexts(&s)[0].1;
        assert!(m.contents.contains("{\\H3;B}"), "{}", m.contents);
    }
}

#[test]
fn annotative_rows_follow_the_active_scale_and_its_moves() {
    for command in ["text", "mtext"] {
        for moved in [false, true] {
            let mut s = Session::new();
            let d = s.doc_mut().unwrap();
            d.header.set_str("CANNOSCALE", "4:1");
            let scale = d.anno_scale("4:1").unwrap().clone();
            let mut hs = Vec::new();
            for (name, x, y) in [("A", 0, 0.0), ("B", 10, 0.4)] {
                let v = s.execute(command, &json!({"at":[x,y],"height":1,"text":name})).unwrap();
                let h = cadcraft_doc::Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap();
                s.doc_mut()
                    .unwrap()
                    .modify_entity(h, |e| {
                        e.common.anno_scales = vec![scale.clone()];
                        if moved && x == 0 {
                            e.common.move_at("4:1", cadcraft_geom::Vec2::new(0.0, 1.0));
                        }
                    })
                    .unwrap();
                hs.push(v["handle"].clone());
            }
            s.execute("txt2mtxt", &json!({"handles":hs})).unwrap();
            assert!(mtexts(&s)[0].1.contents.starts_with(if moved { "A" } else { "B" }), "{command}, moved {moved}");
        }
    }
}

#[test]
fn a_large_style_height_survives_on_either_line() {
    for tall_first in [true, false] {
        let mut s = Session::new();
        s.execute("style", &json!({"name":"TALL","height":1e6})).unwrap();
        let a = s.execute("text", &json!({"at":[0,0],"height":500000,"text":"A"})).unwrap();
        let b = s.execute("text", &json!({"at":[0,1],"height":1,"text":"B"})).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(b["handle"].as_str().unwrap()).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::Text(t) = &mut e.kind else { panic!("text") };
                (t.height, t.style) = (1e-9, "TALL".into());
            })
            .unwrap();
        let mut hs = [a["handle"].clone(), b["handle"].clone()];
        if tall_first {
            hs.reverse();
        }
        s.execute("txt2mtxt", &json!({"handles":hs,"sort":"selection"})).unwrap();
        let m = &mtexts(&s)[0].1;
        let laid = cadcraft_render::layout_mtext_entity(s.doc().unwrap(), m);
        let heights = line_extents(&laid.strokes);
        assert_eq!(heights.len(), 2);
        let (tall, short) = if tall_first { (heights[0], heights[1]) } else { (heights[1], heights[0]) };
        assert!(tall > 1.5 * short, "{}: {heights:?}", m.contents);
    }
}

#[test]
fn the_top_of_a_two_point_text_is_above_its_baseline() {
    for align in [cadcraft_doc::HAlign::Fit, cadcraft_doc::HAlign::Aligned] {
        let mut s = Session::new();
        let lower = s.execute("text", &json!({"at":[0,0],"height":1,"text":"A"})).unwrap();
        let upper = s.execute("text", &json!({"at":[10,0],"height":1,"text":"B"})).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(lower["handle"].as_str().unwrap()).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::Text(t) = &mut e.kind else { panic!("text") };
                t.halign = align;
                t.valign = cadcraft_doc::VAlign::Top;
                t.align_pt = Some(cadcraft_geom::Vec3::new(1.0, 0.0, 0.0));
            })
            .unwrap();
        s.execute("txt2mtxt", &json!({"handles":[lower["handle"],upper["handle"]]})).unwrap();
        assert_eq!(mtexts(&s)[0].1.contents, "B\\PA");
    }
}

#[test]
fn an_unrepresentable_height_does_not_consume_the_selection() {
    let mut s = Session::new();
    let a = s.execute("text", &json!({"at":[0,0],"height":1,"text":"A"})).unwrap();
    let b = s.execute("text", &json!({"at":[0,1],"height":1,"text":"B"})).unwrap();
    let h = cadcraft_doc::Handle::parse_hex(b["handle"].as_str().unwrap()).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::Text(t) = &mut e.kind else { panic!("text") };
            t.height = 1e6;
        })
        .unwrap();
    let before = s.doc().unwrap().model.clone();
    assert!(s.execute("txt2mtxt", &json!({"handles":[a["handle"],b["handle"]],"sort":"selection"})).is_err());
    assert!(s.doc().unwrap().model == before);
}

fn fitted_top(align: cadcraft_doc::HAlign) -> (Session, cadcraft_doc::Handle) {
    let mut s = Session::new();
    let r = s.execute("text", &json!({"at":[0,0],"height":1,"text":"Text"})).unwrap();
    let h = cadcraft_doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::Text(t) = &mut e.kind else { panic!() };
            t.halign = align;
            t.valign = cadcraft_doc::VAlign::Top;
            t.align_pt = Some(cadcraft_geom::Vec3::new(10., 10., 0.));
        })
        .unwrap();
    (s, h)
}

#[test]
fn textfit_preserves_the_drawn_start_of_top_aligned_text() {
    for align in [cadcraft_doc::HAlign::Fit, cadcraft_doc::HAlign::Aligned] {
        let (mut s, h) = fitted_top(align);
        let start = |s: &Session| {
            let d = s.doc().unwrap();
            let EntityKind::Text(t) = &d.entity(h).unwrap().kind else { panic!() };
            crate::cmd::text_justify::text_drawn(d, t).0
        };
        let before = start(&s);
        s.execute("textfit", &json!({"handle":h.hex(),"width":5})).unwrap();
        assert!(start(&s).near(before, 1e-8));
        s.execute("textfit", &json!({"handle":h.hex(),"width":6,"start":[2,3]})).unwrap();
        assert!(start(&s).near(cadcraft_geom::Vec2::new(2., 3.), 1e-8));
    }
}

#[test]
fn separate_mtext_keeps_two_point_direction() {
    for align in [cadcraft_doc::HAlign::Fit, cadcraft_doc::HAlign::Aligned] {
        let (mut s, h) = fitted_top(align);
        s.execute("txt2mtxt", &json!({"handles":[h.hex()],"combine":false})).unwrap();
        assert!((mtexts(&s)[0].1.rotation - std::f64::consts::FRAC_PI_4).abs() < 1e-8);
    }
}

#[test]
fn paragraph_indent_stops_at_the_next_source() {
    let mut s = Session::new();
    let a = s.execute("mtext", &json!({"at":[0,5],"height":1,"text":"\\pl3;Title"})).unwrap();
    let b = s.execute("text", &json!({"at":[0,0],"height":1,"text":"body"})).unwrap();
    s.execute("txt2mtxt", &json!({"handles":[a["handle"],b["handle"]],"sort":"selection"})).unwrap();
    let m = &mtexts(&s)[0].1;
    let layout = cadcraft_render::layout_mtext_rows_entity(s.doc().unwrap(), m);
    assert!(layout.line_starts[0].x > layout.line_starts[1].x);
}

/// Aligned and Fit text is drawn with its baseline below or above the insertion point by the
/// vertical alignment, at the height it is fitted to.
#[test]
fn the_baseline_of_two_point_text_follows_its_vertical_alignment() {
    use cadcraft_doc::{HAlign, VAlign};
    for halign in [HAlign::Fit, HAlign::Aligned] {
        for upside_down in [false, true] {
            let drawn = |valign: VAlign| {
                let mut s = Session::new();
                let r = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "Text"})).unwrap();
                let h = cadcraft_doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
                let set = |e: &mut cadcraft_doc::Entity| {
                    let EntityKind::Text(t) = &mut e.kind else { panic!("a TEXT") };
                    (t.halign, t.valign, t.upside_down, t.align_pt) = (halign, valign, upside_down, Some(cadcraft_geom::Vec3::new(3.0, 0.0, 0.0)));
                };
                s.doc_mut().unwrap().modify_entity(h, set).unwrap();
                let d = s.doc().unwrap();
                let EntityKind::Text(t) = &d.entity(h).unwrap().kind else { panic!("a TEXT") };
                crate::cmd::text_justify::text_drawn(d, t)
            };
            let sign = if upside_down { -1.0 } else { 1.0 };
            let (base, height, ..) = drawn(VAlign::Baseline);
            assert!(base.near(cadcraft_geom::Vec2::ZERO, 1e-9), "{halign:?}");
            // The aligned text is fitted to a height other than the stored one.
            assert_eq!(height < 2.0, halign == HAlign::Aligned, "{halign:?}: {height}");
            for (valign, up) in [(VAlign::Top, -1.0), (VAlign::Middle, -0.5)] {
                let (start, h, ..) = drawn(valign);
                assert!((start.y - sign * up * h).abs() < 1e-9 && start.x.abs() < 1e-9, "{halign:?} {valign:?} {start:?}");
            }
            let (bottom, h, ..) = drawn(VAlign::Bottom);
            assert!(bottom.y * sign > 0.0 && bottom.y.abs() < h, "{halign:?} {bottom:?}");
        }
    }
}

/// The indexed check of which texts share a line gives what comparing every pair gives, for bands
/// of mixed heights.
#[test]
fn the_row_index_agrees_with_comparing_every_pair() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    for _ in 0..200 {
        let mut bands: Vec<(f64, f64)> = (0..12).map(|_| (next(24) as f64 * 0.25, (next(8) + 1) as f64 * 0.5)).collect();
        bands.sort_by(|a, b| (b.0 + b.1 / 2.0).total_cmp(&(a.0 + a.1 / 2.0)));
        let beside = |a: (f64, f64), b: (f64, f64)| (a.0 + a.1).min(b.0 + b.1) - a.0.max(b.0) >= a.1.min(b.1) / 2.0;
        let (mut row, mut members) = (super::Row::default(), Vec::<(f64, f64)>::new());
        for band in bands {
            let every = members.iter().all(|m| beside(*m, band));
            assert_eq!(row.accepts(band.0, band.1, 0.0), every, "{members:?} then {band:?}");
            if !every {
                row.0.clear();
                members.clear();
            }
            row.add(band.0 + band.1 / 2.0, band.0);
            members.push(band);
        }
    }
}

/// An MTEXT turned like the texts around it is ordered along its own direction, whichever side it
/// is attached by.
#[test]
fn a_turned_mtext_reads_in_the_order_of_its_first_line() {
    for attach in ["TL", "TR"] {
        let mut s = Session::new();
        let turn = 37.0_f64;
        let at = |x: f64, y: f64| {
            let p = cadcraft_geom::Vec2::new(x, y).rotate(turn.to_radians());
            [p.x, p.y]
        };
        let right = s.execute("text", &json!({"at": at(20.0, -0.8), "text": "right", "height": 1, "rotation": turn})).unwrap();
        let mtext = json!({"at": at(0.0, 0.0), "text": "mid", "height": 1, "rotation": turn, "justify": attach});
        let mid = s.execute("mtext", &mtext).unwrap();
        let above = s.execute("text", &json!({"at": at(0.0, 5.0), "text": "above", "height": 1, "rotation": turn})).unwrap();
        s.execute("txt2mtxt", &json!({"handles": [right["handle"], mid["handle"], above["handle"]]})).unwrap();
        assert_eq!(mtexts(&s)[0].1.contents, "above\\Pmid\\Pright", "{attach}");
    }
}
