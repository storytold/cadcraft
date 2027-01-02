//! ARCALIGNEDTEXT is read as text along an arc, drawn, and written back with all it held (#5372).

use cadcraft_doc::{ArcText, ArcTextAlign, Common, Drawing, EntityKind, Handle, Space};
use cadcraft_geom::Vec2;

/// The object's groups after `AcDbEntity`, on an arc about 55,30: every one different from its
/// default. (`^ ` in a file is one `^`.)
const FULL: &str = "100\nAcDbArcAlignedText\n1\nRing %%uroad%%u ^ {x}\n2\ntxt.shx\n3\nbig.shx\n7\nStandard\n10\n55\n20\n30\n30\n2\n40\n25\n41\n0.8\n\
     42\n4.5\n43\n0.5\n44\n1.25\n45\n3\n46\n2\n50\n30\n51\n150\n70\n1\n71\n2\n72\n4\n73\n2\n74\n1\n75\n1\n76\n1\n77\n134\n78\n34\n79\n1\n90\n3\n280\n1\n";

fn dxf(entities: &str) -> String {
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nARCALIGNEDTEXT\n2\nAcDbArcAlignedText\n3\nATEXT\n90\n127\n91\n1\n280\n0\n281\n1\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n"
    )
}

fn record(groups: &str) -> String {
    format!("0\nARCALIGNEDTEXT\n5\n2A\n100\nAcDbEntity\n8\n0\n{groups}")
}

fn read(entities: &str) -> Drawing {
    cadcraft_io::read(dxf(entities).as_bytes(), "t.dxf").unwrap()
}

fn text(d: &Drawing) -> Option<ArcText> {
    d.model.iter().find_map(|e| if let EntityKind::ArcText(t) = &e.kind { Some(t.clone()) } else { None })
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn every_value_is_read_and_kept_by_a_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = read(&record(FULL));
    let t = text(&d).unwrap();
    assert_eq!(t.value, "Ring %%uroad%%u ^{x}");
    assert!((t.left_offset, t.right_offset) == (2.0, 3.0) && t.align == ArcTextAlign::Center);
    assert!(t.concave && t.inward && t.reversed && t.bold && t.italic && t.underline);
    for name in ["t.dxf", "t.dwg"] {
        let back = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
        let b = text(&back).unwrap_or_else(|| panic!("{name}: no text along an arc in {:?}", back.model.iter().map(|e| &e.kind).collect::<Vec<_>>()));
        assert!(close(b.start, t.start) && close(b.end, t.end), "{name}");
        assert_eq!(ArcText { start: t.start, end: t.end, ..b }, t, "{name}");
    }
}

/// What a file says of an object this can't draw as it is stays in it word for word.
#[test]
fn what_cannot_be_drawn_is_kept_as_it_was() {
    let tilted = format!("{FULL}210\n0.0\n220\n0.6\n230\n0.8\n");
    let unknown = FULL.replace("\n72\n4\n", "\n72\n9\n");
    let flat = FULL.replace("\n40\n25\n", "\n40\n0\n");
    for groups in [tilted.as_str(), &unknown, &flat, "1\nno subclass\n10\n5\n40\n5\n42\n1\n"] {
        let d = read(&record(groups));
        assert!(text(&d).is_none(), "{groups}");
        let out = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
        // A number may gain its decimal point.
        let plain = |s: &str| s.lines().map(|l| l.trim().trim_end_matches(".0")).collect::<Vec<_>>().join("|");
        assert!(plain(&out).contains(&plain(groups)), "{groups} in {out}");
    }
}

/// Text in a plane seen from behind (normal down) stands where the file puts it and reads forward.
#[test]
fn text_seen_from_behind_stands_in_its_place() {
    let d = read(&record(&format!("{FULL}210\n0\n220\n0\n230\n-1\n")));
    let t = text(&d).unwrap();
    assert!(close(t.center.x, -55.0) && close(t.center.y, 30.0) && close(t.center.z, -2.0), "{:?}", t.center);
    // Its ends change places with the mirroring: 30° and 150° are 150° and 30°.
    assert!(close(t.start, 30f64.to_radians()) && close(t.end, 150f64.to_radians()));
    assert!((t.left_offset, t.right_offset) == (3.0, 2.0), "left and right are the reader's");
}

/// The file names the arc only while the text still stands on it.
#[test]
fn the_link_is_written_while_the_text_is_on_its_arc() {
    let arc = "0\nARC\n5\n2B\n100\nAcDbEntity\n8\n0\n100\nAcDbCircle\n10\n55\n20\n30\n30\n2\n40\n25\n100\nAcDbArc\n50\n30\n51\n150\n";
    let mut d = read(&format!("{arc}{}", record(&format!("{FULL}330\n2B\n"))));
    let again = |d: &Drawing| text(&cadcraft_io::read(&cadcraft_io::write(d, "t.dxf").unwrap(), "t.dxf").unwrap()).unwrap().arc;
    assert_eq!(text(&d).unwrap().arc, Some(Handle(0x2B)));
    assert_eq!(again(&d), Some(Handle(0x2B)));
    // Another size, another height, and another circle through the same two ends.
    let changes: [fn(&mut cadcraft_doc::Arc); 3] = [
        |a| a.radius = 40.0,
        |a| a.center.z = 9.0,
        |a| {
            a.center.y += 25.0;
            (a.start, a.end) = (210f64.to_radians(), 330f64.to_radians());
            std::mem::swap(&mut a.start, &mut a.end);
        },
    ];
    let was = d.entity(Handle(0x2B)).unwrap().kind.clone();
    for change in changes {
        d.modify_entity(Handle(0x2B), |e| {
            e.kind = was.clone();
            if let EntityKind::Arc(a) = &mut e.kind {
                change(a);
            }
        })
        .unwrap();
        assert_eq!(again(&d), None, "{:?}", d.entity(Handle(0x2B)).unwrap().kind);
    }
    // A whole circle, and next to nothing of it, have both ends in the same place.
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::ArcText(_))).unwrap().handle;
    d.modify_entity(h, |e| {
        if let EntityKind::ArcText(t) = &mut e.kind {
            t.end = t.start;
        }
    })
    .unwrap();
    for (sweep, linked) in [(0.0, Some(Handle(0x2B))), (1e-11, None)] {
        d.modify_entity(Handle(0x2B), |e| {
            e.kind = was.clone();
            if let EntityKind::Arc(a) = &mut e.kind {
                a.end = a.start + sweep;
            }
        })
        .unwrap();
        assert_eq!(again(&d), linked, "{sweep}");
    }
    // The text takes the ends of its arc as they are, however short that is.
    let end = |e: &mut cadcraft_doc::Entity| match &mut e.kind {
        EntityKind::Arc(a) => a.end = a.start + 5e-13,
        EntityKind::ArcText(t) => t.end = t.start + 5e-13,
        _ => {}
    };
    d.modify_entity(h, end).unwrap();
    d.modify_entity(Handle(0x2B), end).unwrap();
    assert_eq!(again(&d), Some(Handle(0x2B)));
}

/// A text without a font of its own goes on following its style after a save.
#[test]
fn a_text_follows_its_style_after_a_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    let t = ArcText { font: String::new(), big_font: String::new(), ..text(&read(&record(FULL))).unwrap() };
    let own = ArcText { font: "arial.ttf".into(), ..t.clone() };
    for t in [t, own] {
        d.add(&Space::Model, Common::default(), EntityKind::ArcText(t)).unwrap();
    }
    for name in ["t.dxf", "t.dwg"] {
        let back = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
        let fonts: Vec<String> =
            back.model.iter().filter_map(|e| if let EntityKind::ArcText(t) = &e.kind { Some(t.font.clone()) } else { None }).collect();
        assert_eq!(fonts, ["", "arial.ttf"], "{name}");
    }
}

/// A text that follows its style names the font as the STYLE record does, for other programs to
/// find, and follows it again when read. A font of its own that the style's would be written as
/// with portable fonts stays its own without them.
#[test]
fn a_text_names_the_font_its_style_is_written_with() {
    cadcraft_io::dwg_worker::allow_in_process();
    let full = text(&read(&record(FULL))).unwrap();
    for (font, portable, written, shapes) in
        [("CADCraft Stroke", false, "txt", "1"), ("DejaVuSans.ttf", true, "verdana.ttf", "0"), ("DejaVuSans.ttf", false, "DejaVuSans.ttf", "0")]
    {
        let mut d = Drawing { portable_fonts: portable, ..Drawing::new_metric() };
        let style = cadcraft_doc::TextStyle { name: "Ring".into(), font: font.into(), ..Default::default() };
        d.text_styles.push(style);
        let t = ArcText { style: "Ring".into(), font: String::new(), big_font: String::new(), ..full.clone() };
        d.add(&Space::Model, Common::default(), EntityKind::ArcText(t.clone())).unwrap();
        let out = cadcraft_io::write(&d, "t.dxf").unwrap();
        let tags = craft_dxf::parse(&out).unwrap();
        let own = tags.iter().skip_while(|t| !(t.code == 100 && t.str() == "AcDbArcAlignedText"));
        let group = |code: i32| own.clone().find(|t| t.code == code).unwrap().str().trim().to_string();
        assert_eq!((group(2).as_str(), group(79).as_str()), (written, shapes), "{font}");
        if !portable {
            d.add(&Space::Model, Common::default(), EntityKind::ArcText(ArcText { font: "verdana.ttf".into(), ..t })).unwrap();
        }
        for name in ["t.dxf", "t.dwg"] {
            let back = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
            let fonts: Vec<&str> =
                back.model.iter().filter_map(|e| if let EntityKind::ArcText(t) = &e.kind { Some(t.font.as_str()) } else { None }).collect();
            assert_eq!(fonts, if portable { vec![""] } else { vec!["", "verdana.ttf"] }, "{font} {name}");
            assert_eq!(back.text_style("Ring").unwrap().font, font, "{name}");
        }
    }
}

/// A font of its own that is the name the style's font is written under, while the style's font
/// is another one, stays the text's own after a save: it names the same file when read.
#[test]
fn a_font_of_its_own_named_as_the_style_is_written_is_kept() {
    cadcraft_io::dwg_worker::allow_in_process();
    let full = text(&read(&record(FULL))).unwrap();
    let stem = |s: &str| {
        let s = s.trim().to_ascii_lowercase();
        s.rsplit_once('.').map_or(s.clone(), |(stem, _)| stem.to_string())
    };
    for (style_font, portable, own) in [("CADCraft Stroke", false, "txt"), ("DejaVuSans.ttf", true, "verdana.ttf")] {
        let mut d = Drawing { portable_fonts: portable, ..Drawing::new_metric() };
        d.text_styles.push(cadcraft_doc::TextStyle { name: "Ring".into(), font: style_font.into(), ..Default::default() });
        let t = ArcText { style: "Ring".into(), font: own.into(), big_font: String::new(), bold: false, italic: false, ..full.clone() };
        d.add(&Space::Model, Common::default(), EntityKind::ArcText(t)).unwrap();
        for name in ["t.dxf", "t.dwg"] {
            let back = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
            let b = text(&back).unwrap();
            assert!(cadcraft_render::arc_text_own_font(&back, &b), "{own} {name}: drawn with its style's font");
            assert_eq!(stem(&b.font), stem(own), "{name}");
            assert_eq!(back.text_style("Ring").unwrap().font, style_font, "{name}");
        }
    }
}

/// Two styles whose names differ by the case of a letter outside ASCII are two styles: a font of
/// the one is a font of its own for a text in the other.
#[test]
fn a_font_of_a_style_with_nearly_the_same_name_is_kept() {
    let mut d = Drawing::new_metric();
    let style = d.text_styles.iter().next().unwrap().clone();
    for (name, font) in [("Ä", "arial.ttf"), ("ä", "times.ttf")] {
        d.text_styles.push(cadcraft_doc::TextStyle { name: name.into(), font: font.into(), big_font: String::new(), ..style.clone() });
    }
    let t = ArcText { style: "ä".into(), font: "arial.ttf".into(), big_font: String::new(), ..text(&read(&record(FULL))).unwrap() };
    d.add(&Space::Model, Common::default(), EntityKind::ArcText(t)).unwrap();
    let back = cadcraft_io::read(&cadcraft_io::write(&d, "t.dxf").unwrap(), "t.dxf").unwrap();
    assert_eq!(text(&back).unwrap().font, "arial.ttf");
}

/// A drawing that had none gets the class the object needs, once.
#[test]
fn a_new_text_brings_its_class() {
    let mut d = Drawing::new_metric();
    let t = text(&read(&record(FULL))).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::ArcText(t.clone())).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::ArcText(t)).unwrap();
    let out = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    assert_eq!(out.matches("AcDbArcAlignedText").count(), 3, "one class and a marker in each of the two");
    let back = cadcraft_io::read(out.as_bytes(), "t.dxf").unwrap();
    let again = String::from_utf8(cadcraft_io::write(&back, "t.dxf").unwrap()).unwrap();
    assert_eq!(again.matches("AcDbArcAlignedText").count(), 3, "and still one after another save");
}

/// The object is in the picture an export makes.
#[test]
fn it_is_drawn_along_the_arc() {
    let d = read(&record(FULL));
    let list = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
    let c = Vec2::new(55.0, 30.0);
    let points: Vec<Vec2> = list.prims.iter().flat_map(|p| list.points(p).to_vec()).collect();
    let (near, far) = points.iter().fold((f64::INFINITY, 0.0f64), |(n, f), p| (n.min(p.dist(c)), f.max(p.dist(c))));
    assert!(points.len() > 20 && near > 15.0 && far < 26.0, "{} points from {near} to {far}", points.len());
}
