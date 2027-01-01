use cadcraft_color::Color;
use cadcraft_doc::*;
use cadcraft_geom::{PolyVertex, Vec2, Vec3};

use crate::*;

#[path = "../tests/support/pdf_read.rs"]
mod pdf_read;

fn sample() -> Drawing {
    let mut d = Drawing::new_imperial();
    d.layers.push(Layer { name: "Walls".into(), color: Color::Index(1), ..Layer::default() });
    let c = |l: &str| Common { layer: l.into(), ..Common::default() };
    d.add(&Space::Model, c("Walls"), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) })).unwrap();
    d.add(&Space::Model, c("0"), EntityKind::Circle(Circle { center: Vec3::new(3.0, 4.0, 0.0), radius: 2.5 })).unwrap();
    d.add(&Space::Model, c("0"), EntityKind::Arc(Arc { center: Vec3::ZERO, radius: 1.0, start: 0.5, end: 2.0 })).unwrap();
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::LwPolyline(LwPolyline {
            vertices: vec![PolyVertex::new(Vec2::ZERO), PolyVertex::with_bulge(Vec2::new(4.0, 0.0), 0.5), PolyVertex::new(Vec2::new(4.0, 3.0))],
            closed: true,
            const_width: 0.0,
            elevation: 0.0,
            plinegen: false,
        }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::Text(Text {
            insert: Vec3::new(1.0, 1.0, 0.0),
            align_pt: None,
            height: 0.25,
            value: "Hello Café".into(),
            rotation: 0.3,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: HAlign::Left,
            valign: VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::MText(MText {
            insert: Vec3::new(5.0, 5.0, 0.0),
            height: 0.2,
            width: 3.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "line one\\Pline two".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::Ellipse(Ellipse {
            center: Vec3::new(8.0, 8.0, 0.0),
            major: Vec3::new(3.0, 0.0, 0.0),
            ratio: 0.5,
            start: 0.0,
            end: std::f64::consts::TAU,
        }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::Spline(cadcraft_geom::Spline::from_fit_points(&[Vec2::ZERO, Vec2::new(1.0, 2.0), Vec2::new(3.0, 1.0), Vec2::new(4.0, 3.0)])),
    )
    .unwrap();
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::Dimension(Dimension {
            kind: DimKind::Linear { rotation: 0.0 },
            defpt: Vec3::new(0.0, -1.0, 0.0),
            text_mid: Vec3::ZERO,
            p13: Vec3::ZERO,
            p14: Vec3::new(10.0, 0.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: String::new(),
            style: "Standard".into(),
            measurement: 10.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
            insertion_point: Vec3::ZERO,
        }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::Hatch(Hatch {
            pattern: "ANSI31".into(),
            solid: false,
            loops: vec![HatchLoop {
                vertices: vec![PolyVertex::new(Vec2::ZERO), PolyVertex::new(Vec2::new(2.0, 0.0)), PolyVertex::new(Vec2::new(2.0, 2.0))],
                outer: true,
                boundary_flags: Some(3),
                sources: Vec::new(),
            }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        }),
    )
    .unwrap();
    let mut b = Block::new("Bolt");
    b.entities.push(Entity::new(Handle(0x50), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 0.25 })));
    d.blocks.insert("Bolt".into(), std::sync::Arc::new(b));
    d.add(
        &Space::Model,
        c("0"),
        EntityKind::Insert(Insert {
            block: "Bolt".into(),
            insert: Vec3::new(2.0, 2.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
    )
    .unwrap();
    d.add(&Space::Paper("Layout1".into()), c("0"), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0) })).unwrap();
    d
}

#[test]
fn dxf_roundtrip_preserves_entities() {
    let d = sample();
    let text = write_dxf(&d);
    let back = read_dxf(text.as_bytes()).unwrap();
    let kinds = |d: &Drawing| d.model.iter().map(|e| e.kind.type_name()).collect::<Vec<_>>();
    assert_eq!(kinds(&back), kinds(&d));
    assert_eq!(back.layer("Walls").unwrap().color, Color::Index(1));
    assert!(back.block("Bolt").is_some());
    assert_eq!(back.layout("Layout1").unwrap().entities.len(), 1);
    // Geometry survives.
    for (a, b) in d.model.iter().zip(back.model.iter()) {
        match (&a.kind, &b.kind) {
            (EntityKind::Line(x), EntityKind::Line(y)) => assert_eq!(x, y),
            (EntityKind::Circle(x), EntityKind::Circle(y)) => assert_eq!(x, y),
            (EntityKind::LwPolyline(x), EntityKind::LwPolyline(y)) => assert_eq!(x.vertices, y.vertices),
            (EntityKind::Text(x), EntityKind::Text(y)) => {
                assert_eq!(x.value, y.value);
                assert!((x.rotation - y.rotation).abs() < 1e-9);
            }
            (EntityKind::MText(x), EntityKind::MText(y)) => assert_eq!(x.contents, y.contents),
            (EntityKind::Hatch(x), EntityKind::Hatch(y)) => assert_eq!(x.loops, y.loops),
            _ => {}
        }
        assert_eq!(a.handle, b.handle);
        assert_eq!(a.common.layer, b.common.layer);
    }
    // Handles stay unique after reading.
    let mut back = back;
    let h = back.new_handle();
    assert!(back.entity(h).is_none());
}

#[test]
fn lwpolyline_elevation_roundtrips() {
    for elevation in [5.0, -2.5, 0.0] {
        let mut d = Drawing::new_metric();
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::LwPolyline(LwPolyline {
                vertices: vec![PolyVertex::new(Vec2::ZERO), PolyVertex::new(Vec2::new(10.0, 0.0)), PolyVertex::new(Vec2::new(10.0, 10.0))],
                closed: true,
                const_width: 0.0,
                elevation,
                plinegen: false,
            }),
        )
        .unwrap();
        let back = roundtrip(&d);
        let again = roundtrip(&back);
        for doc in [&back, &again] {
            let p = first(doc, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
            assert_eq!(p.elevation, elevation);
            assert_eq!(p.vertices.len(), 3);
        }
    }
}

#[test]
fn second_roundtrip_is_stable() {
    let d = sample();
    let t1 = write_dxf(&d);
    let d2 = read_dxf(t1.as_bytes()).unwrap();
    let d3 = read_dxf(write_dxf(&d2).as_bytes()).unwrap();
    assert_eq!(d2.model.len(), d3.model.len());
}

#[test]
fn layer_transparency_and_description_roundtrip() {
    // Issues #96 and #97: both are LAYER xdata (AcCmTransparency, AcAecLayerStandard).
    let layers = [("T0", 0, ""), ("T1", 1, "One"), ("T40", 40, "Existing brick walls to remain"), ("T90", 90, "Ångström – ünïcode")];
    let mut d = Drawing::new_imperial();
    for (name, transparency, description) in layers {
        d.layers.push(Layer {
            name: name.into(),
            transparency,
            description: description.into(),
            color: Color::Index(1),
            plot: false,
            ..Layer::default()
        });
    }
    let long = "é".repeat(200);
    d.layers.push(Layer { name: "Long".into(), description: long.clone(), ..Layer::default() });
    let text = write_dxf(&d);
    let back = read_dxf(text.as_bytes()).unwrap();
    for (name, transparency, description) in layers {
        let l = back.layer(name).unwrap();
        assert_eq!((l.transparency, l.description.as_str(), l.color, l.plot), (transparency, description, Color::Index(1), false), "{name}");
    }
    // An xdata string holds at most 255 bytes; the cut falls on a character boundary.
    assert_eq!(back.layer("Long").unwrap().description, long[..254]);
    // AutoCAD's encoding: the alpha with the "by alpha" flag, under registered applications.
    assert!(text.contains("AcCmTransparency\r\n1071\r\n33554585\r\n"), "40% is alpha 153");
    assert_eq!(text.matches("AcDbRegAppTableRecord\r\n  2\r\nAcCmTransparency").count(), 1);
    assert!(text.contains("AcDbRegAppTableRecord\r\n  2\r\nAcAecLayerStandard"));
    // Values that aren't "by alpha" (ByLayer, ByBlock, junk) leave the layer opaque.
    for v in [0, 0x0100_0000, -1, i64::MAX] {
        assert_eq!(crate::dxf_ext::transparency_from_dxf(v), None, "{v:#x}");
    }
    assert_eq!(crate::dxf_ext::transparency_from_dxf(0x0200_00ff), Some(0));
    assert_eq!(crate::dxf_ext::transparency_from_dxf(0x0200_0000), Some(90));
}

#[test]
fn block_definition_properties_and_constant_attdefs_roundtrip() {
    let mut d = Drawing::new_metric();
    let mut b = Block::new("Title");
    (b.description, b.units, b.explodable) = ("Drawing title block".into(), 4, false);
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: "ACME".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let attdef = |tag: &str, invisible: bool, constant: bool| Attrib {
        tag: tag.into(),
        text: text.clone(),
        invisible,
        constant,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    for (i, a) in [attdef("COMPANY", false, true), attdef("SECRET", true, true), attdef("SHEET", false, false)].into_iter().enumerate() {
        b.entities.push(Entity::new(Handle(0x500 + i as u64), EntityKind::AttDef(a)));
    }
    d.blocks.insert("Title".into(), std::sync::Arc::new(b));
    d.blocks.insert("Plain".into(), std::sync::Arc::new(Block::new("Plain")));
    d.bump_handseed(Handle(0x510));
    let back = roundtrip(&d);
    let t = back.block("Title").unwrap();
    assert_eq!((t.description.as_str(), t.units, t.explodable), ("Drawing title block", 4, false));
    let flags: Vec<(String, bool, bool)> = t
        .entities
        .iter()
        .filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some((a.tag.clone(), a.invisible, a.constant)) } else { None })
        .collect();
    assert_eq!(flags, [("COMPANY".into(), false, true), ("SECRET".into(), true, true), ("SHEET".into(), false, false)]);
    let p = back.block("Plain").unwrap();
    assert_eq!((p.description.as_str(), p.units, p.explodable), ("", 0, true));
}

#[test]
fn reads_r12_style_polyline_and_paper_flag() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nPOLYLINE\n8\n0\n66\n1\n70\n1\n0\nVERTEX\n8\n0\n10\n0\n20\n0\n0\nVERTEX\n8\n0\n10\n5\n20\n0\n42\n1\n0\nVERTEX\n8\n0\n10\n5\n20\n5\n0\nSEQEND\n0\nLINE\n67\n1\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    assert_eq!(d.model.len(), 1);
    match &d.model.iter().next().unwrap().kind {
        EntityKind::LwPolyline(p) => {
            assert_eq!(p.vertices.len(), 3);
            assert!(p.closed);
            assert_eq!(p.vertices[1].bulge, 1.0);
        }
        _ => panic!(),
    }
    assert_eq!(d.layouts[0].entities.len(), 1);
}

/// #4578: a written GROUP's members name it as a persistent reactor (ACAD_REACTORS), as AutoCAD
/// writes it, so other readers keep the membership live.
#[test]
fn group_members_name_their_group_as_a_reactor() {
    let mut d = Drawing::new_metric();
    let h1 = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })).unwrap();
    let h2 = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(0.0, 1.0, 0.0) })).unwrap();
    d.groups.push(Group { name: "G1".into(), description: String::new(), selectable: true, members: vec![h1, h2] });
    let text = write_dxf(&d);
    // DXF group codes are right-aligned to three characters ("  0", "  5").
    let marker = "\r\n  0\r\nGROUP\r\n  5\r\n";
    let at = text.find(marker).expect("a GROUP object") + marker.len();
    let gh = &text[at..at + text[at..].find("\r\n").unwrap()];
    for h in [h1, h2] {
        let hex = h.hex();
        let eat = text.find(&format!("\r\n  5\r\n{hex}\r\n")).expect("the member is written");
        let record = &text[eat..eat + text[eat..].find("\r\n  0\r\n").unwrap()];
        assert!(record.contains("{ACAD_REACTORS"), "member {hex} has reactors: {record}");
        assert!(record.contains(&format!("\r\n330\r\n{gh}\r\n")), "member {hex} names group {gh}: {record}");
    }
}

#[test]
fn entity_transparency_roundtrips_as_group_440() {
    // Issue #132: ByLayer writes nothing, ByBlock 0x01000000, a percentage its alpha | 0x02000000.
    let ts = [Transparency::ByLayer, Transparency::ByBlock, Transparency::Percent(0), Transparency::Percent(40), Transparency::Percent(90)];
    let mut d = Drawing::new_imperial();
    for (i, t) in ts.iter().enumerate() {
        let y = i as f64;
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(1.0, y, 0.0) });
        d.add(&Space::Model, Common { transparency: *t, ..Common::default() }, line).unwrap();
    }
    let text = write_dxf(&d);
    assert_eq!(text.matches("\r\n440\r\n").count(), 4, "ByLayer writes no 440");
    assert!(text.contains("\r\n440\r\n16777216\r\n"), "ByBlock");
    assert!(text.contains("\r\n440\r\n33554585\r\n"), "40% is alpha 153");
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.model.iter().map(|e| e.common.transparency).collect::<Vec<_>>(), ts);
    // Values that are neither ByBlock nor "by alpha" read as ByLayer.
    let text = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n440\n-1\n10\n0\n20\n0\n11\n1\n21\n1\n0\nLINE\n8\n0\n440\n33554432\n10\n0\n20\n0\n11\n1\n21\n1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    assert_eq!(d.model.iter().map(|e| e.common.transparency).collect::<Vec<_>>(), [Transparency::ByLayer, Transparency::Percent(90)]);
}

/// #2856: some writers put an entity's layer, colour, lineweight and linetype right after the
/// entity's own subclass marker, leaving the AcDbEntity subclass empty. They are the entity's,
/// not layer 0 and ByLayer. The entity's own groups that reuse an AcDbEntity code (an MTEXT's
/// column width is 48, also the linetype scale) are not taken for them, and an ARC in the
/// usual order reads as before.
#[test]
fn entity_groups_after_the_entitys_own_subclass_marker_are_read() {
    let misplaced = "8\nDzialki\n62\n3\n370\n50\n6\nDASHED\n";
    let entity = |kind: &str, marker: &str, own: &str| format!("0\n{kind}\n100\nAcDbEntity\n100\n{marker}\n{misplaced}{own}");
    let records = [
        entity("LINE", "AcDbLine", "10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n0\n"),
        entity("CIRCLE", "AcDbCircle", "10\n0\n20\n0\n30\n0\n40\n1\n"),
        entity("TEXT", "AcDbText", "10\n0\n20\n0\n30\n0\n40\n1\n1\nA\n100\nAcDbText\n"),
        entity("INSERT", "AcDbBlockReference", "2\nB\n10\n0\n20\n0\n30\n0\n"),
        entity("POINT", "AcDbPoint", "10\n0\n20\n0\n30\n0\n"),
        entity("MTEXT", "AcDbMText", "10\n0\n20\n0\n30\n0\n40\n1\n1\nA\n75\n1\n76\n1\n48\n5\n49\n1\n"),
        format!("0\nARC\n100\nAcDbEntity\n{misplaced}100\nAcDbCircle\n10\n0\n20\n0\n30\n0\n40\n1\n100\nAcDbArc\n50\n0\n51\n90\n"),
    ];
    let blocks = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n3\nB\n0\nENDBLK\n8\n0\n0\nENDSEC\n";
    let text = format!("{blocks}0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n", records.concat());
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    assert_eq!(d.model.iter().count(), records.len());
    for e in d.model.iter() {
        let c = &e.common;
        let read = (c.layer.as_str(), c.color, c.lineweight, c.linetype.as_str(), c.ltscale);
        assert_eq!(read, ("Dzialki", Color::from_aci(3), Lineweight::from_dxf(50), "DASHED", 1.0), "{}", e.kind.type_name());
    }
}

/// Common groups written after the entity's geometry, or split between AcDbEntity and the
/// entity's own subclass, are read for the types whose own data does not use the codes (#2856);
/// an MTEXT's column width (48) stays its own.
#[test]
fn entity_groups_anywhere_in_a_plain_record_are_read() {
    let common = "62\n3\n370\n50\n6\nDASHED\n48\n2\n380\n1\n";
    let after = |kind: &str, marker: &str, own: &str| format!("0\n{kind}\n100\nAcDbEntity\n100\n{marker}\n{own}8\nDzialki\n{common}");
    let split = |kind: &str, marker: &str, own: &str| format!("0\n{kind}\n100\nAcDbEntity\n8\nDzialki\n100\n{marker}\n{common}{own}");
    let point = "10\n0\n20\n0\n30\n0\n";
    let line = format!("{point}11\n1\n21\n1\n31\n0\n");
    let circle = format!("{point}40\n1\n");
    let mut records = Vec::new();
    for layout in [&after as &dyn Fn(&str, &str, &str) -> String, &split] {
        records.push(layout("LINE", "AcDbLine", &line));
        records.push(layout("CIRCLE", "AcDbCircle", &circle));
        records.push(layout("ARC", "AcDbCircle", &format!("{circle}100\nAcDbArc\n50\n0\n51\n90\n")));
        records.push(layout("TEXT", "AcDbText", &format!("{circle}1\nA\n100\nAcDbText\n")));
        records.push(layout("INSERT", "AcDbBlockReference", &format!("2\nB\n{point}")));
        records.push(layout("POINT", "AcDbPoint", point));
        records.push(layout("INSERT", "AcDbMInsertBlock", &format!("2\nB\n{point}70\n2\n71\n3\n44\n5\n45\n5\n")));
        records.push(layout("LWPOLYLINE", "AcDbPolyline", "90\n2\n70\n0\n10\n0\n20\n0\n10\n1\n20\n1\n"));
    }
    let mtext = format!("0\nMTEXT\n100\nAcDbEntity\n8\nDzialki\n100\nAcDbMText\n{circle}1\nA\n75\n1\n76\n1\n48\n5\n49\n1\n62\n3\n");
    // A colour or plot style set inside AcDbEntity wins over a later one, with the layer inside too or not.
    let inside = format!(
        "0\nLINE\n100\nAcDbEntity\n8\nDzialki\n62\n3\n380\n1\n100\nAcDbLine\n{line}420\n255\n380\n0\n0\nLINE\n100\nAcDbEntity\n62\n3\n380\n1\n100\nAcDbLine\n8\nDzialki\n420\n255\n380\n0\n{line}"
    );
    let blocks = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n3\nB\n0\nENDBLK\n8\n0\n0\nENDSEC\n";
    let text = format!("{blocks}0\nSECTION\n2\nENTITIES\n{}{inside}{mtext}0\nENDSEC\n0\nEOF\n", records.concat());
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    let read: Vec<_> = d.model.iter().collect();
    assert_eq!(read.len(), records.len() + 3);
    let (last, read) = read.split_last().unwrap();
    let (plain, inside) = read.split_at(records.len());
    for (n, e) in plain.iter().enumerate() {
        let c = &e.common;
        let got = (c.layer.as_str(), c.color, c.lineweight, c.linetype.as_str(), c.ltscale, c.plot_style.as_str());
        assert_eq!(got, ("Dzialki", Color::from_aci(3), Lineweight::from_dxf(50), "DASHED", 2.0, "ByBlock"), "{n} {}", e.kind.type_name());
    }
    for e in inside {
        let c = &e.common;
        assert_eq!((c.layer.as_str(), c.color, c.plot_style.as_str()), ("Dzialki", Color::from_aci(3), "ByBlock"), "inside AcDbEntity");
    }
    assert_eq!((last.common.color, last.common.ltscale), (Color::ByLayer, 1.0), "the MTEXT's own groups");
}

/// A record that owns the ones after it (an INSERT its ATTRIBs, a POLYLINE its VERTEXes) takes
/// no common group from them.
#[test]
fn entity_groups_do_not_reach_into_the_next_record() {
    let head = |kind: &str, marker: &str| format!("0\n{kind}\n100\nAcDbEntity\n8\nOwn\n100\n{marker}\n10\n0\n20\n0\n30\n0\n");
    let other = "100\nAcDbEntity\n8\nOther\n62\n3\n370\n50\n48\n2\n380\n1\n";
    let insert = format!(
        "{}66\n1\n2\nB\n0\nATTRIB\n{other}100\nAcDbText\n10\n0\n20\n0\n40\n1\n1\nA\n100\nAcDbAttribute\n2\nT\n70\n0\n0\nSEQEND\n{other}",
        head("INSERT", "AcDbBlockReference")
    );
    let polyline = format!(
        "{}66\n1\n70\n0\n0\nVERTEX\n{other}100\nAcDbVertex\n100\nAcDb2dVertex\n10\n0\n20\n0\n0\nVERTEX\n{other}100\nAcDbVertex\n100\nAcDb2dVertex\n10\n1\n20\n1\n0\nSEQEND\n{other}",
        head("POLYLINE", "AcDb2dPolyline")
    );
    let blocks = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n3\nB\n0\nENDBLK\n8\n0\n0\nENDSEC\n";
    let text = format!("{blocks}0\nSECTION\n2\nENTITIES\n{insert}{polyline}0\nENDSEC\n0\nEOF\n");
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    assert_eq!(d.model.iter().count(), 2);
    for e in d.model.iter() {
        let c = &e.common;
        let got = (c.layer.as_str(), c.color, c.lineweight, c.ltscale, c.plot_style.as_str());
        let plain = Common::default();
        assert_eq!(got, ("Own", Color::ByLayer, plain.lineweight, 1.0, plain.plot_style.as_str()), "{}", e.kind.type_name());
    }
}

/// An application-defined group (`102 {` to `102 }`) holds the application's own codes. They are
/// not the entity's colour or plot style, and a 100 among them does not end its common groups.
#[test]
fn application_group_codes_are_not_common_groups() {
    let line = |prefix: &str, late: &str| format!("0\nLINE\n100\nAcDbEntity\n{prefix}8\nOwn\n100\nAcDbLine\n10\n0\n20\n0\n11\n1\n21\n1\n{late}");
    let app = |groups: &str| format!("102\n{{APP\n{groups}102\n}}\n");
    let records = [
        line(&app("62\n1\n"), "62\n3\n"),
        line(&format!("{}62\n3\n", app("62\n1\n")), ""),
        line(&format!("{}62\n3\n380\n1\n", app("100\nOther\n")), ""),
        line(&format!("62\n3\n{}", app("380\n1\n")), ""),
    ];
    let text = format!("0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n", records.concat());
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    let read: Vec<_> = d.model.iter().map(|e| (e.common.color, e.common.plot_style.as_str())).collect();
    let (own_colour, none) = (Color::from_aci(3), Common::default().plot_style);
    assert_eq!(read, [(own_colour, none.as_str()), (own_colour, none.as_str()), (own_colour, "ByBlock"), (own_colour, none.as_str())]);
}

/// Nor are they an ATTRIB's own layer, colour, linetype, lineweight or visibility.
#[test]
fn application_group_codes_are_not_an_attributes_own_properties() {
    let app = "102\n{APP\n8\nTheirs\n6\nTHEIRS\n62\n1\n370\n50\n60\n1\n102\n}\n";
    let text = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n3\nB\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\nHost\n2\nB\n10\n0\n20\n0\n66\n1\n0\nATTRIB\n100\nAcDbEntity\n{app}8\nOwn\n\
         100\nAcDbText\n10\n0\n20\n0\n40\n1\n1\nA\n100\nAcDbAttribute\n2\nT\n70\n0\n0\nSEQEND\n0\nENDSEC\n0\nEOF\n"
    );
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    let insert = d.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None }).unwrap();
    let a = &insert.attribs[0];
    assert_eq!((a.props.layer.as_deref(), a.props.color, a.props.linetype.as_deref(), a.props.lineweight), (Some("Own"), None, None, None));
    assert!(!a.modes.hidden);
}

/// An ATTRIB's colour or lineweight written where it is not read leaves its definition's, not an
/// explicit ByLayer.
#[test]
fn an_attributes_unread_colour_and_lineweight_are_not_overrides() {
    let attrib =
        |late: &str| format!("0\nATTRIB\n100\nAcDbEntity\n8\nOwn\n100\nAcDbText\n10\n0\n20\n0\n40\n1\n1\nA\n100\nAcDbAttribute\n2\nT\n70\n0\n{late}");
    let text = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n3\nB\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\nHost\n2\nB\n10\n0\n20\n0\n66\n1\n{}{}0\nSEQEND\n0\nENDSEC\n0\nEOF\n",
        attrib("62\n3\n370\n50\n"),
        attrib("420\n255\n"),
    );
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    let insert = d.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None }).unwrap();
    assert_eq!(insert.attribs.len(), 2);
    for a in &insert.attribs {
        assert_eq!((a.props.layer.as_deref(), a.props.color, a.props.lineweight), (Some("Own"), None, None));
    }
}

/// Several SORTENTSTABLEs for one space sort it once, in the last table's order.
#[test]
fn repeated_sortents_tables_use_the_last() {
    let table =
        |a: u32, b: u32| format!("0\nSORTENTSTABLE\n5\n{:X}\n100\nAcDbSortentsTable\n330\n1F\n331\nA\n5\n{a:X}\n331\nB\n5\n{b:X}\n", 0x100 + a);
    let mut t = String::from(
        "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nBLOCK_RECORD\n0\nBLOCK_RECORD\n5\n1F\n2\n*Model_Space\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nLINE\n5\nA\n330\n1F\n10\n0\n20\n0\n11\n1\n21\n1\n0\nLINE\n5\nB\n330\n1F\n10\n0\n20\n0\n11\n2\n21\n2\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n",
    );
    for _ in 0..1000 {
        t.push_str(&table(2, 1));
    }
    t.push_str(&table(1, 2));
    t.push_str("0\nENDSEC\n0\nEOF\n");
    let d = read(t.as_bytes(), "s.dxf").unwrap();
    assert_eq!(d.model.iter().map(|e| e.handle.0).collect::<Vec<_>>(), [0xA, 0xB]);
    let reversed = t.replacen(&table(1, 2), &table(2, 1), 1);
    let d = read(reversed.as_bytes(), "s.dxf").unwrap();
    assert_eq!(d.model.iter().map(|e| e.handle.0).collect::<Vec<_>>(), [0xB, 0xA]);
}

/// A table declaring 10 000 rows and no columns (or the reverse) is read as an empty table.
#[test]
fn table_with_an_empty_dimension_allocates_nothing() {
    for (rows, cols) in [(10_000, 0), (0, 10_000)] {
        let t = format!("0\nSECTION\n2\nENTITIES\n0\nACAD_TABLE\n100\nAcDbTable\n91\n{rows}\n92\n{cols}\n0\nENDSEC\n0\nEOF\n");
        let d = read(t.as_bytes(), "t.dxf").unwrap();
        let tables: Vec<_> = d.model.iter().filter_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t) } else { None }).collect();
        assert_eq!(tables.len(), 1, "the table is read");
        for t in tables {
            assert!(t.row_heights.is_empty() && t.col_widths.is_empty() && t.cells.is_empty());
        }
    }
}

/// Many distinct layer, linetype and style names (in the tables and on entities) read in linear
/// time, with the duplicate rules kept: first LTYPE wins, last STYLE wins, layers case-insensitive.
#[test]
fn many_distinct_symbol_names_read_quickly() {
    const N: usize = 40_000;
    let mut t = String::from("0\nSECTION\n2\nTABLES\n");
    for i in 0..N {
        t.push_str(&format!("0\nLTYPE\n2\nLT{i}\n3\nfirst\n0\nSTYLE\n2\nST{i}\n40\n1\n"));
    }
    t.push_str("0\nLTYPE\n2\nlt0\n3\nsecond\n0\nSTYLE\n2\nst0\n40\n2\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    for i in 0..N {
        t.push_str(&format!("0\nLINE\n8\nL{i}\n10\n0\n20\n0\n11\n1\n21\n1\n"));
    }
    t.push_str("0\nLINE\n8\nl0\n10\n0\n20\n0\n11\n1\n21\n1\n0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "many.dxf").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "took {:?}", started.elapsed());
    assert!(d.layers.len() > N && d.layers.len() < N + 3, "{}", d.layers.len());
    assert_eq!(d.linetype("LT0").map(|l| l.description.as_str()), Some("first"));
    assert_eq!(d.text_style("ST0").map(|s| s.height), Some(2.0));
}

/// Many distinct dimension style names read in linear time, with the duplicate rule kept: a later
/// record of a name in other case replaces the first, which keeps its place and takes the later
/// record's name, also the Standard style a drawing starts with (#1924). The names share their
/// first 200 bytes, so comparing two costs about that.
#[test]
fn many_distinct_dimension_style_names_read_quickly() {
    const N: usize = 20_000;
    let name = |i: usize| format!("D{}{i:06}", "x".repeat(199));
    let mut t = String::from("0\nSECTION\n2\nTABLES\n");
    for i in 0..N {
        t.push_str(&format!("0\nDIMSTYLE\n2\n{}\n70\n0\n40\n1\n", name(i)));
    }
    t.push_str(&format!("0\nDIMSTYLE\n2\n{}\n70\n0\n40\n2\n", name(0).to_ascii_uppercase()));
    t.push_str("0\nDIMSTYLE\n2\nSTANDARD\n70\n0\n40\n3\n0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "many.dxf").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let styles: Vec<(&str, f64)> = d.dim_styles.iter().map(|s| (s.name.as_str(), s.scale)).collect();
    assert_eq!(styles.len(), N + 1);
    assert_eq!(styles.first(), Some(&("STANDARD", 3.0)));
    assert_eq!(styles.get(1), Some(&(name(0).to_ascii_uppercase().as_str(), 2.0)));
    assert_eq!(styles.get(2), Some(&(name(1).as_str(), 1.0)));
}

/// Many distinct view and UCS names read in linear time, with the duplicate rule kept: a later
/// record of a name in other case replaces the first, which keeps its place and takes the later
/// record's name (#1924). The names share their first 200 bytes, so comparing two costs about that.
#[test]
fn many_distinct_view_and_ucs_names_read_quickly() {
    const N: usize = 20_000;
    let name = |kind: char, i: usize| format!("{kind}{}{i:06}", "x".repeat(199));
    let view = |n: &str, height: u32| format!("0\nVIEW\n2\n{n}\n70\n0\n40\n{height}\n41\n1\n10\n0\n20\n0\n");
    let ucs = |n: &str, x: usize| format!("0\nUCS\n2\n{n}\n70\n0\n10\n{x}\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n12\n0\n22\n1\n32\n0\n");
    let mut t = String::from("0\nSECTION\n2\nTABLES\n");
    for i in 0..N {
        t.push_str(&view(&name('V', i), 1));
        t.push_str(&ucs(&name('U', i), i));
    }
    t.push_str(&view(&name('V', 0).to_ascii_uppercase(), 2));
    t.push_str(&ucs(&name('U', 0).to_ascii_uppercase(), 7));
    t.push_str("0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "many.dxf").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let views: Vec<(&str, f64)> = d.views.iter().map(|v| (v.name.as_str(), v.height)).collect();
    assert_eq!(views.len(), N);
    assert_eq!(views.first(), Some(&(name('V', 0).to_ascii_uppercase().as_str(), 2.0)));
    assert_eq!(views.get(1), Some(&(name('V', 1).as_str(), 1.0)));
    let ucss: Vec<(&str, f64)> = d.ucss.iter().map(|u| (u.name.as_str(), u.origin.x)).collect();
    assert_eq!(ucss.len(), N);
    assert_eq!(ucss.first(), Some(&(name('U', 0).to_ascii_uppercase().as_str(), 7.0)));
    assert_eq!(ucss.get(1), Some(&(name('U', 1).as_str(), 1.0)));
}

/// Layouts that each name one of many UCSs read and save in linear time, and each keeps the name of
/// its UCS (#1924). The names share their first 200 bytes, so comparing two costs about that.
#[test]
fn many_layouts_naming_many_ucss_read_and_save_quickly() {
    const N: usize = 10_000;
    let name = |kind: char, i: usize| format!("{kind}{}{i:06}", "x".repeat(199));
    let mut t = String::from("0\nSECTION\n2\nTABLES\n");
    for i in 0..N {
        let u = name('U', i);
        t.push_str(&format!("0\nUCS\n5\n{:X}\n2\n{u}\n70\n0\n10\n{i}\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n12\n0\n22\n1\n32\n0\n", 0x10000 + i));
    }
    t.push_str("0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n");
    for i in 0..N {
        let l = name('L', i);
        t.push_str(&format!(
            "0\nLAYOUT\n5\n{:X}\n100\nAcDbPlotSettings\n100\nAcDbLayout\n1\n{l}\n71\n{}\n13\n{i}\n23\n0\n33\n0\n16\n1\n26\n0\n36\n0\n17\n0\n27\n1\n37\n0\n330\n0\n345\n{:X}\n",
            0x1000 + i,
            i + 1,
            0x10000 + i
        ));
    }
    t.push_str("0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "ucss.dxf").unwrap();
    let saved = write_dxf(&d);
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let named = d.layouts.iter().filter(|l| l.ucs.as_ref().is_some_and(|u| u.name == name('U', l.tab_order as usize - 1))).count();
    assert_eq!(named, N);
    let again = read_dxf(saved.as_bytes()).unwrap();
    assert_eq!(again.layouts.iter().filter(|l| l.ucs.as_ref().is_some_and(|u| !u.name.is_empty())).count(), N);
}

/// A layout's named UCS is the first UCS of that name, without case, whose frame is the layout's:
/// what scanning the UCSs finds, also when a name's first UCS has another frame.
#[test]
fn a_layouts_named_ucs_is_the_first_of_its_name_with_its_frame() {
    use cadcraft_geom::Vec3;
    let ucs = |name: &str, x: f64| Ucs {
        name: name.into(),
        origin: Vec3::new(x, 0.0, 0.0),
        x_axis: Vec3::new(1.0, 0.0, 0.0),
        y_axis: Vec3::new(0.0, 1.0, 0.0),
    };
    let ucss = [ucs("Front", 0.0), ucs("FRONT", 1.0), ucs("front", 1.0), ucs("Side", 2.0), ucs("", 3.0), ucs(" Pad", 4.0)];
    let names = crate::dxf_ext::UcsNames::new(&ucss);
    let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    for name in ["Front", "front", "FRONT", " front ", "Side", "side", "", "  ", "Pad", " Pad", "Back"] {
        for origin in [0.0, 1.0, 2.0, 3.0, 4.0, 5.0].map(|o| Vec3::new(o, 0.0, 0.0)) {
            let want = crate::dxf_ext::named_ucs(&ucss, name, origin, x, y).map(std::ptr::from_ref);
            assert_eq!(names.named(name, origin, x, y).map(std::ptr::from_ref), want, "{name:?} {origin:?}");
        }
    }
    assert_eq!(names.named("front", Vec3::new(1.0, 0.0, 0.0), x, y).map(|u| u.name.as_str()), Some("FRONT"));
}

/// Many distinct table and multileader style names read in linear time, with the duplicate rule
/// kept: a later style of a name in other case replaces the first, which keeps its place and takes
/// the later style's name, also the Standard style a drawing starts with (#1924). The names share
/// their first 200 bytes, so comparing two costs about that.
#[test]
fn many_distinct_table_and_multileader_style_names_read_quickly() {
    const N: usize = 20_000;
    let name = |kind: char, i: usize| format!("{kind}{}{i:06}", "x".repeat(199));
    // Each style: a dictionary entry naming its handle, and the object (TABLESTYLE margin 40 or
    // MLEADERSTYLE arrow size 44 set to `v`).
    let mut entries = String::new();
    let mut objects = String::new();
    let mut h = 0x1000;
    let mut style = |kind: &str, n: &str, v: f64| {
        h += 1;
        entries.push_str(&format!("3\n{n}\n350\n{h:X}\n"));
        let own = if kind == "TABLESTYLE" { format!("100\nAcDbTableStyle\n40\n{v}\n") } else { format!("100\nAcDbMLeaderStyle\n44\n{v}\n") };
        objects.push_str(&format!("0\n{kind}\n5\n{h:X}\n{own}"));
    };
    for (kind, k) in [("TABLESTYLE", 'T'), ("MLEADERSTYLE", 'M')] {
        for i in 0..N {
            style(kind, &name(k, i), 1.0);
        }
        style(kind, &name(k, 0).to_ascii_uppercase(), 2.0);
        style(kind, "STANDARD", 3.0);
    }
    let t = format!("0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nA0\n100\nAcDbDictionary\n{entries}{objects}0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "many.dxf").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let tables: Vec<(&str, f64)> = d.table_styles.iter().map(|s| (s.name.as_str(), s.margin)).collect();
    let mleaders: Vec<(&str, f64)> = d.mleader_styles.iter().map(|s| (s.name.as_str(), s.arrow_size)).collect();
    for (styles, k) in [(tables, 'T'), (mleaders, 'M')] {
        assert_eq!(styles.len(), N + 1);
        assert_eq!(styles.first(), Some(&("STANDARD", 3.0)));
        assert_eq!(styles.get(1), Some(&(name(k, 0).to_ascii_uppercase().as_str(), 2.0)));
        assert_eq!(styles.get(2), Some(&(name(k, 1).as_str(), 1.0)));
    }
}

/// The most multiline styles a file can hold, with long names, read in linear time, with the
/// duplicate rule kept: a later style of a name in other case replaces the first, which keeps its
/// place and takes the later style's name, also the STANDARD style a drawing starts with (#1924).
/// The names share their first 1 000 bytes, so comparing two costs about that.
#[test]
fn many_multiline_style_names_read_quickly() {
    const N: usize = 9_998;
    let name = |i: usize| format!("L{}{i:06}", "x".repeat(999));
    let style = |n: &str, description: &str| format!("0\nMLINESTYLE\n100\nAcDbMlineStyle\n2\n{n}\n70\n0\n3\n{description}\n71\n1\n49\n0\n");
    let mut t = String::from("0\nSECTION\n2\nOBJECTS\n");
    for i in 0..N {
        t.push_str(&style(&name(i), "first"));
    }
    t.push_str(&style(&name(0).to_ascii_uppercase(), "second"));
    t.push_str(&style("standard", "third"));
    t.push_str("0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "mlines.dxf").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let styles: Vec<(&str, &str)> = d.mline_styles.iter().map(|s| (s.name.as_str(), s.description.as_str())).collect();
    assert_eq!(styles.len(), N + 1);
    assert_eq!(styles.first(), Some(&("standard", "third")));
    assert_eq!(styles.get(1), Some(&(name(0).to_ascii_uppercase().as_str(), "second")));
    assert_eq!(styles.get(2), Some(&(name(1).as_str(), "first")));
}

/// Many viewport configurations read in linear time, with the rule kept: a record adds a tile to
/// the first configuration of its name, in any case, which keeps its own name, also from a later
/// TABLES section (#1924). The names share their first 200 bytes, so comparing two costs about
/// that.
#[test]
fn many_viewport_configurations_read_quickly() {
    const N: usize = 20_000;
    let name = |i: usize| format!("V{}{i:06}", "x".repeat(199));
    let record = |n: &str, x: f64| format!("0\nVPORT\n2\n{n}\n70\n0\n10\n0\n20\n0\n11\n1\n21\n1\n12\n{x}\n22\n0\n40\n10\n41\n1\n");
    let mut t = String::from("0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVPORT\n");
    for i in 0..N {
        t.push_str(&record(&name(i), 1.0));
    }
    t.push_str(&record(&name(0).to_ascii_uppercase(), 2.0));
    t.push_str("0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVPORT\n");
    t.push_str(&record(&name(1).to_ascii_uppercase(), 3.0));
    t.push_str("0\nENDTAB\n0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "vports.dxf").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let configs: Vec<(&str, Vec<f64>)> =
        d.vports.iter().filter(|c| c.name.starts_with('V')).map(|c| (c.name.as_str(), c.tiles.iter().map(|t| t.center.x).collect())).collect();
    assert_eq!(configs.len(), N);
    assert_eq!(configs.first(), Some(&(name(0).as_str(), vec![1.0, 2.0])));
    assert_eq!(configs.get(1), Some(&(name(1).as_str(), vec![1.0, 3.0])));
    assert_eq!(configs.get(2), Some(&(name(2).as_str(), vec![1.0])));
}

/// The value of group `code` in each record of type `kind` (its first, if repeated), in file order.
fn first_groups(p: &[(String, String)], kind: &str, code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut inside, mut found) = (false, false);
    for (c, v) in p {
        if c == "0" {
            (inside, found) = (v.trim() == kind, false);
        } else if inside && !found && c == code {
            out.push(v.trim().to_string());
            found = true;
        }
    }
    out
}

/// Every dictionary entry: its handle to its name.
fn entry_names(p: &[(String, String)]) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let (mut inside, mut name) = (false, None);
    for (c, v) in p {
        match c.as_str() {
            "0" => (inside, name) = (v.trim() == "DICTIONARY", None),
            "3" if inside => name = Some(v.trim().to_string()),
            "350" | "360" if inside => {
                if let Some(n) = name.take() {
                    out.insert(v.trim().to_string(), n);
                }
            }
            _ => {}
        }
    }
    out
}

/// Saving many multileaders among many multileader styles takes linear time (#1924), and each is
/// written as before: pointing at the first style of its name (ignoring case), else at the
/// drawing's first style, with the landing gap of the first style of its name, else the default
/// one. The names share their first 200 bytes, so comparing two costs about that.
#[test]
fn many_multileaders_among_many_styles_save_quickly() {
    const N: usize = 10_000;
    let name = |i: usize| format!("M{}{i:06}", "x".repeat(199));
    let missing = |i: usize| format!("M{}z{i:05}", "x".repeat(199));
    let mut d = Drawing::new_imperial();
    if let Some(first) = d.mleader_styles.first_mut() {
        first.landing_gap = 0.25;
    }
    d.mleader_styles.extend((0..N).map(|i| MLeaderStyle { name: name(i), landing_gap: 0.5, ..MLeaderStyle::default() }));
    d.mleader_styles.push(MLeaderStyle { name: name(N - 1).to_ascii_uppercase(), landing_gap: 0.75, ..MLeaderStyle::default() });
    let mleader = |style: String, x: f64| {
        EntityKind::MLeader(MLeader {
            leaders: vec![vec![Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 1.0, 0.0)]],
            landing: Vec3::new(x + 2.0, 1.0, 0.0),
            dogleg: 0.5,
            text: None,
            style,
            arrow_size: 1.0,
            spline: false,
            block: None,
        })
    };
    for i in 0..N {
        d.add(&Space::Model, Common::default(), mleader(missing(i), i as f64)).unwrap();
    }
    d.add(&Space::Model, Common::default(), mleader(name(N - 1).to_ascii_uppercase(), -1.0)).unwrap();
    // As a MULTILEADER (R2007 and later): older files get a LEADER and its content instead.
    let started = std::time::Instant::now();
    let saved = dxf_2018(&d);
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let p = pairs(&saved);
    let entries = entry_names(&p);
    let styles: Vec<&str> = first_groups(&p, "MULTILEADER", "340").iter().filter_map(|h| entries.get(h)).map(String::as_str).collect();
    let gaps: Vec<f64> = first_groups(&p, "MULTILEADER", "145").iter().filter_map(|v| v.parse().ok()).collect();
    assert_eq!((styles.len(), gaps.len()), (N + 1, N + 1));
    let default_gap = MLeaderStyle::default().landing_gap;
    assert!(styles[..N].iter().all(|s| *s == "Standard"), "a missing style points at the first style");
    assert!(gaps[..N].iter().all(|g| *g == default_gap), "a missing style writes the default landing gap");
    assert_eq!((styles[N], gaps[N]), (name(N - 1).as_str(), 0.5), "the first style of the name");
}

/// A multileader's own groups (AutoLISP's entity data) carry its style's landing gap, found
/// without the styles a save plans.
#[test]
fn a_multileaders_entity_groups_have_its_styles_landing_gap() {
    let mut d = Drawing::new_imperial();
    d.mleader_styles.push(MLeaderStyle { name: "Notes".into(), landing_gap: 0.5, ..MLeaderStyle::default() });
    let m = MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0)]],
        landing: Vec3::new(2.0, 1.0, 0.0),
        dogleg: 0.5,
        text: None,
        style: "NOTES".into(),
        arrow_size: 1.0,
        spline: false,
        block: None,
    };
    let h = d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
    let e = d.entity(h).unwrap().clone();
    let (kind, tags) = entity_groups(&d, &e);
    assert_eq!(kind, "MULTILEADER");
    assert_eq!(tags.iter().find(|t| t.code == 145).map(|t| t.f64()), Some(0.5));
}

/// Many tables from another writer naming a table style the file lacks, among many table styles,
/// read and save in linear time (#1924). Each table takes the text height of the style of its
/// name (ignoring case), else the default one, as before, and is saved pointing at that style,
/// else at the drawing's first one. The names share their first 200 bytes.
#[test]
fn many_tables_among_many_table_styles_read_and_save_quickly() {
    const N: usize = 10_000;
    let name = |i: usize| format!("T{}{i:06}", "x".repeat(199));
    let missing = format!("T{}z{:05}", "x".repeat(199), 0);
    let upper = name(N - 1).to_ascii_uppercase();
    // Tables whose style (342) is a dictionary entry with no TABLESTYLE: the missing name for the
    // first N, the last style's name in upper case for the last one.
    let mut t = String::from("0\nSECTION\n2\nENTITIES\n");
    for i in 0..=N {
        let style = if i < N { "F0000" } else { "F0001" };
        t.push_str(&format!(
            "0\nACAD_TABLE\n5\n{:X}\n100\nAcDbBlockReference\n10\n{i}\n20\n0\n30\n0\n100\nAcDbTable\n342\n{style}\n91\n1\n92\n1\n141\n1\n142\n1\n",
            0x100000 + i
        ));
    }
    t.push_str(&format!(
        "0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nA0\n100\nAcDbDictionary\n3\n{missing}\n350\nF0000\n3\n{upper}\n350\nF0001\n"
    ));
    for i in 0..N {
        t.push_str(&format!("3\n{}\n350\n{:X}\n", name(i), 0x10000 + i));
    }
    for i in 0..N {
        t.push_str(&format!("0\nTABLESTYLE\n5\n{:X}\n100\nAcDbTableStyle\n7\n\n140\n0.5\n", 0x10000 + i));
    }
    t.push_str("0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "tables.dxf").unwrap();
    let saved = write_dxf(&d);
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let tables: Vec<(&str, f64)> =
        d.model.iter().filter_map(|e| if let EntityKind::Table(t) = &e.kind { Some((t.style.as_str(), t.text_height)) } else { None }).collect();
    let default_height = TableStyle::default().text_height;
    assert_eq!(tables.len(), N + 1);
    assert!(tables[..N].iter().all(|t| *t == (missing.as_str(), default_height)), "a missing style gives the default height");
    assert_eq!(tables[N], (upper.as_str(), 0.5), "the style of the name in other case");
    let p = pairs(&saved);
    let entries = entry_names(&p);
    let styles: Vec<&str> = first_groups(&p, "ACAD_TABLE", "342").iter().filter_map(|h| entries.get(h)).map(String::as_str).collect();
    assert_eq!(styles.len(), N + 1);
    assert!(styles[..N].iter().all(|s| *s == "Standard"), "a missing style points at the first style");
    assert_eq!(styles[N], name(N - 1));
}

/// Saving many multilines that each name a style the drawing lacks takes linear time (#1924). As
/// before, each missing style is written once, with the elements of the first multiline naming it,
/// and each multiline points at the first style of its name, ignoring case and surrounding spaces,
/// or at STANDARD when it names none.
#[test]
fn many_multilines_naming_missing_styles_save_quickly() {
    const N: usize = 10_000;
    let missing = |i: usize| format!("L{}{i:06}", "x".repeat(199));
    let mut d = Drawing::new_imperial();
    let mline = |style: String, x: f64| {
        let def = MLineStyle { name: style.clone(), ..MLineStyle::default() };
        let vertex = |x: f64| MLineVertex { p: Vec3::new(x, 0.0, 0.0), cuts: Vec::new() };
        EntityKind::MLine(MLine {
            style,
            def,
            scale: 1.0,
            justification: MLineJust::default(),
            closed: false,
            no_start_caps: false,
            no_end_caps: false,
            vertices: vec![vertex(x), vertex(x + 1.0)],
        })
    };
    for i in 0..N {
        d.add(&Space::Model, Common::default(), mline(missing(i), i as f64)).unwrap();
    }
    d.add(&Space::Model, Common::default(), mline(missing(N - 1).to_ascii_uppercase(), -1.0)).unwrap();
    let mut padded = mline(format!(" {} ", missing(0)), -2.0);
    if let EntityKind::MLine(m) = &mut padded {
        m.def.elements = vec![MLineElement { offset: 0.25, ..MLineElement::default() }];
    }
    d.add(&Space::Model, Common::default(), padded).unwrap();
    d.add(&Space::Model, Common::default(), mline("  ".into(), -3.0)).unwrap();
    let started = std::time::Instant::now();
    let saved = write_dxf(&d);
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let p = pairs(&saved);
    let entries = entry_names(&p);
    let styles: Vec<&str> = first_groups(&p, "MLINE", "340").iter().filter_map(|h| entries.get(h)).map(String::as_str).collect();
    let want: Vec<String> = (0..N).map(missing).chain([missing(N - 1), missing(0), "STANDARD".into()]).collect();
    assert_eq!(styles, want);
    assert_eq!(first_groups(&p, "MLINESTYLE", "2").len(), N + 1, "STANDARD and each missing style once");
    let offsets: Vec<f64> = first_groups(&p, "MLINESTYLE", "49").iter().filter_map(|v| v.parse().ok()).collect();
    assert!(offsets.len() == N + 1 && !offsets.contains(&0.25), "a later multiline does not change the style");
}

/// A multiline style whose name has spaces around it in the file is read with the name trimmed, so
/// its multilines, whose lookup trims, find it: a save writes it once and points them at it.
#[test]
fn a_padded_multiline_style_name_is_saved_once() {
    let t = "0\nSECTION\n2\nENTITIES\n0\nMLINE\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbMline\n2\n Road \n40\n1\n70\n0\n71\n1\n72\n2\n73\n2\n\
             10\n0\n20\n0\n30\n0\n11\n0\n21\n0\n31\n0\n12\n1\n22\n0\n32\n0\n13\n0\n23\n1\n33\n0\n74\n2\n41\n0\n41\n0\n75\n0\n74\n2\n41\n0\n41\n0\n75\n0\n\
             11\n1\n21\n0\n31\n0\n12\n1\n22\n0\n32\n0\n13\n0\n23\n1\n33\n0\n74\n2\n41\n0\n41\n0\n75\n0\n74\n2\n41\n0\n41\n0\n75\n0\n\
             0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n0\nMLINESTYLE\n5\n200\n100\nAcDbMlineStyle\n2\n Road \n70\n0\n3\npadded\n71\n2\n\
             49\n0.25\n62\n256\n6\nBYLAYER\n49\n-0.25\n62\n256\n6\nBYLAYER\n0\nENDSEC\n0\nEOF\n";
    let d = read(t.as_bytes(), "padded.dxf").unwrap();
    assert_eq!(d.mline_styles.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["STANDARD", "Road"]);
    let p = pairs(&write_dxf(&d));
    let entries = entry_names(&p);
    assert_eq!(first_groups(&p, "MLINESTYLE", "2"), ["STANDARD", "Road"], "one Road style");
    let styles: Vec<&str> = first_groups(&p, "MLINE", "340").iter().filter_map(|h| entries.get(h)).map(String::as_str).collect();
    assert_eq!(styles, ["Road"]);
}

/// Many layouts with every paper-space object in one of the last of them read in linear time.
/// Each object goes to the first layout of its exact name, as before: not to an earlier one whose
/// name differs only in case, nor to a later one of the same name (#1924).
#[test]
fn many_layouts_read_quickly() {
    const N: usize = 40_000;
    let name = |i: usize| format!("L{}{i:06}", "x".repeat(47));
    let last = name(0).to_ascii_uppercase();
    // Layout N is the active one (its block record is *Paper_Space): paper-space objects without
    // an owner go to it. It and layout N + 1 have the first layout's name in other case.
    let mut t = String::from("0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nBLOCK_RECORD\n0\nBLOCK_RECORD\n5\n1F\n2\n*Paper_Space\n0\nENDTAB\n0\nENDSEC\n");
    t.push_str("0\nSECTION\n2\nENTITIES\n");
    for i in 0..N {
        t.push_str(&format!("0\nLINE\n8\n0\n67\n1\n10\n{i}\n20\n0\n11\n{i}\n21\n1\n"));
    }
    t.push_str("0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n");
    for i in 0..N + 2 {
        let (n, owner) = if i < N { (name(i), "0") } else { (last.clone(), if i == N { "1F" } else { "0" }) };
        t.push_str(&format!("0\nLAYOUT\n5\n{:X}\n100\nAcDbPlotSettings\n100\nAcDbLayout\n1\n{n}\n71\n{}\n330\n{owner}\n", 0x1000 + i, i + 1));
    }
    t.push_str("0\nENDSEC\n0\nEOF\n");
    let started = std::time::Instant::now();
    let d = read(t.as_bytes(), "layouts.dxf").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    let objects: Vec<(&str, usize)> = d.layouts.iter().map(|l| (l.name.as_str(), l.entities.len())).collect();
    assert_eq!(objects.len(), N + 2);
    assert_eq!(objects.first(), Some(&(name(0).as_str(), 0)));
    assert_eq!(objects.get(N..), Some(&[(last.as_str(), N), (last.as_str(), 0)][..]));
}

/// Elements with many duplicate attributes are read in bounded time.
#[test]
fn svg_duplicate_attributes_are_not_rescanned() {
    let dup = " x=\"1\"".repeat(20_000);
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{}</svg>", format!("<rect{dup} width=\"1\" height=\"1\"/>").repeat(20));
    let started = std::time::Instant::now();
    let _ = read(svg.as_bytes(), "dup.svg");
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
}

/// A TEXT with a field whose child is the field itself (a compound field with a self reference).
const HOSTILE_FIELD: &str = "0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nD1\n3\nACAD_FIELD\n350\nD2\n\
0\nDICTIONARY\n5\nD2\n3\nTEXT\n350\nF1\n\
0\nFIELD\n5\nF1\n2\n%<\\_FldIdx 0>%%<\\_FldIdx 0>%%<\\_FldIdx 0>%\n90\n1\n360\nF1\n97\n0\n301\n\n\
0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nTEXT\n5\nA1\n102\n{ACAD_XDICTIONARY\n360\nD1\n102\n}\n1\nx\n40\n1\n10\n0\n20\n0\n0\nENDSEC\n0\nEOF\n";

/// `texts` texts with one field of 64 children that all name the same long child: through one
/// extension dictionary (`shared`), or each through its own to one field dictionary.
fn linked_field_file(texts: usize, shared: bool) -> String {
    use std::fmt::Write as _;
    let mut s = String::from("0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nD2\n330\n1000\n3\nTEXT\n360\nF1\n");
    for i in 0..if shared { 1 } else { texts } {
        let _ = write!(s, "0\nDICTIONARY\n5\n{:X}\n330\n{:X}\n3\nACAD_FIELD\n360\nD2\n", 0x1000 + i, 0x9000 + i);
    }
    let _ = write!(s, "0\nFIELD\n5\nF1\n330\nD2\n2\n%<\\_FldIdx 0>%\n90\n64\n{}97\n0\n301\n\n", "360\nF2\n".repeat(64));
    let _ = write!(s, "0\nFIELD\n5\nF2\n330\nF1\n2\n\\AcVar ctab \\f {}\n90\n0\n97\n0\n301\nMODEL\n0\nENDSEC\n", "x".repeat(65_000));
    s.push_str("0\nSECTION\n2\nENTITIES\n");
    for i in 0..texts {
        let dictionary = 0x1000 + if shared { 0 } else { i };
        let _ = write!(s, "0\nTEXT\n5\n{:X}\n102\n{{ACAD_XDICTIONARY\n360\n{dictionary:X}\n102\n}}\n1\nMODEL\n40\n1\n10\n0\n20\n0\n", 0x9000 + i);
    }
    s.push_str("0\nENDSEC\n0\nEOF\n");
    s
}

/// A file can link one long field from any number of texts: it is read once, not for each.
#[test]
fn a_field_many_texts_link_is_read_once() {
    for shared in [true, false] {
        let reads = |texts: usize| {
            let d = read(linked_field_file(texts, shared).as_bytes(), "x.dxf").unwrap();
            let fields = d.model.iter().filter(|e| d.foreign.text_field(e.handle).is_some()).count();
            assert_eq!(fields, texts, "every text has the field (shared: {shared})");
            d.foreign.object_index.field_reads()
        };
        assert_eq!(reads(200), reads(2), "the reads do not grow with the texts (shared: {shared})");
    }
}

/// `parents` texts, each with its own extension dictionary, field dictionary and compound field,
/// all naming the same long child.
fn many_parent_fields_file(parents: usize) -> String {
    use std::fmt::Write as _;
    let mut s = String::from("0\nSECTION\n2\nOBJECTS\n");
    for i in 0..parents {
        let (x, d, f, t) = (0x1000 + i, 0x3000 + i, 0x5000 + i, 0x9000 + i);
        let _ = write!(s, "0\nDICTIONARY\n5\n{x:X}\n330\n{t:X}\n3\nACAD_FIELD\n360\n{d:X}\n");
        let _ = write!(s, "0\nDICTIONARY\n5\n{d:X}\n330\n{x:X}\n3\nTEXT\n360\n{f:X}\n");
        let _ = write!(s, "0\nFIELD\n5\n{f:X}\n330\n{d:X}\n2\n%<\\_FldIdx 0>%\n90\n1\n360\nF2\n97\n0\n301\n\n");
    }
    let _ = write!(s, "0\nFIELD\n5\nF2\n330\n5000\n2\n\\AcVar ctab \\f {}\n90\n0\n97\n0\n301\nMODEL\n0\nENDSEC\n", "x".repeat(65_000));
    s.push_str("0\nSECTION\n2\nENTITIES\n");
    for i in 0..parents {
        let (x, t) = (0x1000 + i, 0x9000 + i);
        let _ = write!(s, "0\nTEXT\n5\n{t:X}\n102\n{{ACAD_XDICTIONARY\n360\n{x:X}\n102\n}}\n1\nMODEL\n40\n1\n10\n0\n20\n0\n");
    }
    s.push_str("0\nENDSEC\n0\nEOF\n");
    s
}

/// Fields that share a code and children are put together once between them, not at every
/// lookup.
#[test]
fn many_fields_over_one_child_are_expanded_a_bounded_number_of_times() {
    let expansions = |parents: usize, passes: usize| {
        let d = read(many_parent_fields_file(parents).as_bytes(), "x.dxf").unwrap();
        for _ in 0..passes {
            let fields = d.model.iter().filter(|e| d.foreign.text_field(e.handle).is_some()).count();
            assert_eq!(fields, parents);
        }
        d.foreign.object_index.field_expansions()
    };
    assert_eq!(expansions(2, 1), 1, "one code over one child");
    assert_eq!(expansions(2, 3), 1, "a lookup again expands nothing");
    assert_eq!(expansions(200, 3), 1, "the expansions do not grow with the fields");
}

/// Fields that differ can each name one long child: they are put together only as far as the
/// file is long for, once, and the rest show their text as stored.
#[test]
fn differing_fields_over_one_long_child_are_expanded_within_a_budget() {
    let looked = |parents: usize| {
        let file = differing_fields_file(parents, |i| format!("{i} "));
        let d = read(file.as_bytes(), "x.dxf").unwrap();
        let lookup = || d.model.iter().filter_map(|e| d.foreign.text_field(e.handle)).map(|f| f.code.len()).sum::<usize>();
        let first = lookup();
        let expansions = d.foreign.object_index.field_expansions();
        assert_eq!(lookup(), first);
        assert_eq!(d.foreign.object_index.field_expansions(), expansions, "{parents}: a lookup again expands nothing");
        (expansions, first)
    };
    let (few, many) = (looked(200), looked(400));
    assert!(few.0 > 1 && few.0 < 200, "some are expanded, not all: {}", few.0);
    assert!(many.0 <= few.0 + 1, "twice the fields expand no more: {} {}", few.0, many.0);
    assert!(many.1 < 2 * few.1, "nor do the codes handed out grow by a child each: {} {}", few.1, many.1);
}

/// [`many_parent_fields_file`] with field `i`'s code prefixed by `prefix(i)`.
fn differing_fields_file(parents: usize, prefix: impl Fn(usize) -> String) -> String {
    let mut file = many_parent_fields_file(parents);
    for i in 0..parents {
        let (d, f) = (0x3000 + i, 0x5000 + i);
        file = file.replacen(&format!("5\n{f:X}\n330\n{d:X}\n2\n"), &format!("5\n{f:X}\n330\n{d:X}\n2\n{}", prefix(i)), 1);
    }
    file
}

/// Which fields fit in the budget does not depend on which were looked up first.
#[test]
fn fields_over_the_budget_do_not_depend_on_the_order_of_lookups() {
    // Fields 100 and 102 are alike; 101, between them, only adds to the bytes of the file.
    let mut file = differing_fields_file(103, |i| if i == 100 || i == 102 { "A ".into() } else { format!("{i} ") });
    let childless = format!("101 {}\n90\n0\n", "y".repeat(65_000));
    file = file.replacen("101 %<\\_FldIdx 0>%\n90\n1\n360\nF2\n", &childless, 1);
    let d = read(file.as_bytes(), "x.dxf").unwrap();
    let texts: Vec<_> = d.model.iter().map(|e| e.handle).collect();
    assert_eq!(texts.len(), 103);
    let looked = |order: &[usize]| {
        // A copy has worked out nothing yet.
        let foreign = (*d.foreign).clone();
        let mut codes = vec![None; texts.len()];
        for &i in order {
            codes[i] = foreign.text_field(texts[i]).map(|f| (f.code.len(), f.cached));
        }
        codes
    };
    let forward = looked(&(0..103).collect::<Vec<_>>());
    let backward = looked(&(0..103).rev().collect::<Vec<_>>());
    assert_eq!(forward[100], forward[102], "alike fields show alike");
    assert!(forward == backward);
    assert!(forward[0].is_some() && forward[99].is_none(), "the budget runs out");
}

/// A field left out for the budget, or whose code is too long, that has a cached text (here its
/// child's) keeps its field when its text is edited, as a field that can be read does: the edit
/// shows.
#[test]
fn an_edited_text_of_a_field_over_the_budget_is_saved_like_one_of_a_field_too_long() {
    // Field 100's code passes the limit by itself.
    let mut file = differing_fields_file(101, |i| format!("{i} "));
    let long = format!("3\n{0}\n2\n{0}100 ", "z".repeat(40_000));
    file = file.replacen("2\n100 ", &long, 1);
    let mut d = read(file.as_bytes(), "x.dxf").unwrap();
    let texts: Vec<_> = d.model.iter().map(|e| e.handle).collect();
    let (over, too_long) = (texts[99], texts[100]);
    let shown = [over, too_long].map(|h| d.foreign.text_field(h).is_some());
    for h in [over, too_long] {
        d.modify_entity(h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.value = "HELLO".into();
            }
        })
        .unwrap();
    }
    let again = read(crate::write_dxf(&d).as_bytes(), "x.dxf").unwrap();
    let kept = |h| again.foreign.entities.get(&h).is_some_and(|x| x.xdict.is_some());
    assert_eq!((kept(over), kept(too_long)), (true, true));
    for h in [over, too_long] {
        assert!(matches!(again.entity(h).map(|e| &e.kind), Some(EntityKind::Text(t)) if t.value == "HELLO"));
    }
    assert_eq!(shown, [false, false], "neither is a field we can read");
}

/// A field left out for the budget may fit once the fields are worked out again: an edit of its
/// text still shows.
#[test]
fn an_edit_over_the_budget_still_shows_once_the_field_fits() {
    // No text of the child's own: only what the text read as at load tells an edit.
    let file = differing_fields_file(101, |i| format!("{i} ")).replacen("301\nMODEL\n0\nENDSEC", "301\n\n0\nENDSEC", 1);
    let mut d = read(file.as_bytes(), "x.dxf").unwrap();
    let texts: Vec<_> = d.model.iter().map(|e| e.handle).collect();
    let over = texts[99];
    assert!(d.foreign.text_field(over).is_none());
    d.modify_entity(over, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.value = "HELLO".into();
        }
    })
    .unwrap();
    let foreign = std::sync::Arc::make_mut(&mut d.foreign);
    for &h in &texts[..60] {
        foreign.drop_text_field(h);
    }
    let field = d.foreign.text_field(over).expect("it fits now");
    assert_eq!(field.text_for("HELLO", "Model"), None);
    assert!(field.text_for("MODEL", "Model").is_some(), "unedited, it is evaluated");
}

/// An edited MTEXT saved while its field is over budget must not acquire a
/// fresh baseline when earlier fields are removed and the cache is rebuilt.
#[test]
fn over_budget_mtext_keeps_the_edit_on_reopen_and_rebuild() {
    let file = differing_fields_file(101, |i| format!("{i} ")).replacen("301\nMODEL\n0\nENDSEC", "301\n\n0\nENDSEC", 1).replacen(
        "0\nTEXT\n5\n9063\n",
        "0\nMTEXT\n5\n9063\n",
        1,
    );
    let mut d = read(file.as_bytes(), "x.dxf").unwrap();
    let texts: Vec<_> = d.model.iter().map(|e| e.handle).collect();
    let over = texts[99];
    assert!(d.foreign.text_field_uncached(over));
    assert!(d.foreign.text_field(over).is_none());
    d.modify_entity(over, |e| {
        if let EntityKind::MText(m) = &mut e.kind {
            m.contents = "HELLO".into();
        }
    })
    .unwrap();
    let free_budget = |f: &mut cadcraft_doc::foreign::Foreign| f.drop_fields(&texts[1..61], &[], [], None);
    let mut control = (*d.foreign).clone();
    free_budget(&mut control);
    let field = control.text_field(over).expect("the field now fits");
    assert!(field.in_contents("MODEL", "Model").is_some());
    assert!(field.in_contents("HELLO", "Model").is_none());

    let mut again = read(crate::write_dxf(&d).as_bytes(), "x.dxf").unwrap();
    assert!(matches!(&again.entity(over).unwrap().kind, EntityKind::MText(m) if m.contents == "HELLO"));
    free_budget(std::sync::Arc::make_mut(&mut again.foreign));
    assert!(again.foreign.text_field(over).is_none());
    let reopened = read(crate::write_dxf(&again).as_bytes(), "x.dxf").unwrap();
    assert!(reopened.foreign.text_field(over).is_none());
    assert!(matches!(&reopened.entity(over).unwrap().kind, EntityKind::MText(m) if m.contents == "HELLO"));
}

/// Every field a linked one reaches counts for the budget, so a file that fits it exactly still
/// does.
#[test]
fn a_file_at_the_limit_of_the_budget_still_fits() {
    let fit = |parents: usize| {
        let d = read(differing_fields_file(parents, |i| format!("{i} ")).as_bytes(), "x.dxf").unwrap();
        d.model.iter().filter(|e| d.foreign.text_field(e.handle).is_some()).count()
    };
    // As many as fit when every field's bytes count: fewer do if a child's own are left out.
    assert_eq!(fit(68), 68);
}

/// The fields that fit as a file is loaded are those that fit when they are worked out again:
/// every link is in by the first lookup, those of table records too.
#[test]
fn fields_that_fit_at_load_are_those_that_fit_on_a_rebuild() {
    // A layer links a long field that comes first in handle order.
    let layer = "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n5\n20\n102\n{ACAD_XDICTIONARY\n360\n700\n102\n}\n2\n0\n70\n0\n62\n7\n6\nContinuous\n0\nENDTAB\n0\nENDSEC\n";
    let objects = "0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\n700\n330\n20\n3\nACAD_FIELD\n360\n701\n0\nDICTIONARY\n5\n701\n330\n700\n3\nTEXT\n360\n100\n\
0\nFIELD\n5\n100\n330\n701\n2\nlayer %<\\_FldIdx 0>%\n90\n1\n360\nF2\n97\n0\n301\n\n";
    let file = differing_fields_file(103, |i| format!("{i} ")).replacen("0\nSECTION\n2\nOBJECTS\n", objects, 1);
    let d = read(format!("{layer}{file}").as_bytes(), "x.dxf").unwrap();
    assert!(d.foreign.records.get(&("LAYER".to_string(), "0".to_string())).is_some_and(|x| x.xdict.is_some()), "the layer's link is kept");
    let fit = |f: &cadcraft_doc::foreign::Foreign| d.model.iter().map(|e| f.text_field(e.handle).is_some()).collect::<Vec<_>>();
    // A copy has worked out nothing yet.
    let rebuilt = fit(&(*d.foreign).clone());
    assert_eq!(fit(&d.foreign), rebuilt);
    assert!(rebuilt.contains(&true) && rebuilt.contains(&false), "the budget runs out");
}

/// An edit of an attribute's text drops its field on save only when the field has no cached text,
/// whether or not the field can be read.
#[test]
fn an_edited_attribute_keeps_a_field_that_has_a_cached_text() {
    let code = "\\AcVar ctab \\f \"%tc1\"".to_string();
    let long = format!("\\AcVar ctab \\f {}", "x".repeat(70_000));
    for (code, cached, kept) in [(&code, "MODEL", true), (&code, "", false), (&long, "MODEL", true), (&long, "", false)] {
        let file = format!(
            "0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nC\n330\n0\n\
0\nDICTIONARY\n5\nD1\n330\n2B0\n3\nACAD_FIELD\n360\nD2\n\
0\nDICTIONARY\n5\nD2\n330\nD1\n3\nTEXT\n360\nF1\n\
0\nFIELD\n5\nF1\n330\nD2\n2\n%<\\_FldIdx 0>%\n90\n1\n360\nF2\n97\n0\n301\n\n\
0\nFIELD\n5\nF2\n330\nF1\n2\n{code}\n90\n0\n97\n0\n301\n{cached}\n\
0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
0\nINSERT\n5\n40\n66\n1\n2\nX\n10\n0\n20\n0\n\
0\nATTRIB\n5\n2B0\n102\n{{ACAD_XDICTIONARY\n360\nD1\n102\n}}\n330\n40\n10\n0\n20\n0\n40\n1\n1\nMODEL\n2\nT\n70\n0\n\
0\nSEQEND\n5\n2B1\n330\n40\n0\nENDSEC\n0\nEOF\n"
        );
        let mut d = read(file.as_bytes(), "x.dxf").unwrap();
        let h = d.model.iter().next().unwrap().handle;
        d.modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind
                && let Some(a) = i.attribs.first_mut()
            {
                a.text.value = "HELLO".into();
            }
        })
        .unwrap();
        let again = read(crate::write_dxf(&d).as_bytes(), "x.dxf").unwrap();
        let fields = again.foreign.objects.iter().filter(|o| o.kind == "FIELD").count();
        assert_eq!(fields > 0, kept, "cached {cached:?}, code of {} bytes", code.len());
        assert!(matches!(again.model.iter().next().map(|e| &e.kind), Some(EntityKind::Insert(i)) if i.attribs[0].text.value == "HELLO"));
    }
}

/// Fields no text links, as those of table cells, still add their bytes to the budget.
#[test]
fn unlinked_fields_add_to_the_budget() {
    use std::fmt::Write as _;
    let linked = differing_fields_file(80, |i| format!("{i} "));
    let mut unlinked = String::from("0\nSECTION\n2\nOBJECTS\n");
    for i in 0..10 {
        let _ = write!(unlinked, "0\nFIELD\n5\n{:X}\n330\n3000\n2\n{i} {}\n90\n0\n97\n0\n301\n\n", 0x100 + i, "y".repeat(65_000));
    }
    let fit = |file: &str| {
        let d = read(file.as_bytes(), "x.dxf").unwrap();
        d.model.iter().filter(|e| d.foreign.text_field(e.handle).is_some()).count()
    };
    assert!(fit(&linked) < 80, "the linked fields alone do not make room for all of them");
    assert_eq!(fit(&linked.replacen("0\nSECTION\n2\nOBJECTS\n", &unlinked, 1)), 80);
}

/// Fields no text links take nothing from the budget.
#[test]
fn orphan_fields_do_not_use_up_the_budget() {
    use std::fmt::Write as _;
    let mut orphans = String::from("0\nSECTION\n2\nOBJECTS\n");
    for i in 0..100 {
        let _ = write!(orphans, "0\nFIELD\n5\n{:X}\n330\n3000\n2\n{i} %<\\_FldIdx 0>%\n90\n1\n360\nF2\n97\n0\n301\n\n", 0x100 + i);
    }
    let file = many_parent_fields_file(1).replacen("0\nSECTION\n2\nOBJECTS\n", &orphans, 1);
    let d = read(file.as_bytes(), "x.dxf").unwrap();
    assert_eq!(d.foreign.objects.iter().filter(|o| o.kind == "FIELD").count(), 102, "the orphans are kept");
    let text = d.model.iter().next().unwrap().handle;
    assert!(d.foreign.text_field(text).is_some());
}

/// Many small fields can name one long child: what is kept of them must not be a copy of the
/// child's text for each.
#[test]
fn many_fields_over_one_child_do_not_keep_a_copy_each() {
    let kept = |parents: usize| {
        let d = read(many_parent_fields_file(parents).as_bytes(), "x.dxf").unwrap();
        let fields = d.model.iter().filter(|e| d.foreign.text_field(e.handle).is_some_and(|f| f.code.len() > 65_000)).count();
        assert_eq!(fields, parents, "every text has the field with its child's code");
        d.foreign.object_index.field_cache_bytes()
    };
    assert!(kept(200) < 2 * kept(2), "the kept bytes do not grow with the fields");
}

#[test]
fn hostile_dxf_does_not_panic() {
    for t in [
        "0\nSECTION\n2\nENTITIES\n0\nHATCH\n91\n999999999\n92\n2\n93\n99999\n0\nENDSEC\n0\nEOF\n",
        "0\nSECTION\n2\nENTITIES\n0\nSPLINE\n71\n99\n40\n1\n10\n0\n20\n0\n0\nENDSEC\n0\nEOF\n",
        "0\nSECTION\n2\nENTITIES\n0\nINSERT\n66\n1\n2\nX\n0\nATTRIB\n0\nENDSEC\n",
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n0\nINSERT\n2\nA\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nA\n0\nENDSEC\n0\nEOF\n",
        "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n42\n5\n20\n1\n0\nENDSEC\n0\nEOF\n",
        // A text whose field names itself as its own child, and a dictionary chain that loops.
        HOSTILE_FIELD,
        &linked_field_file(64, true),
        &many_parent_fields_file(64),
    ] {
        if let Ok(d) = read(t.as_bytes(), "x.dxf") {
            let _ = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
            let _ = d.extents(&Space::Model);
        }
    }
}

// Regression test for #1336: the LAYER table of a DXF had no record cap, so a hostile file could
// grow the layer list without bound (its VIEW/UCS/VPORT peers stop at one million records).
#[test]
fn dxf_layer_table_stops_at_the_record_cap() {
    use std::fmt::Write as _;
    let records = 1_000_100;
    let mut text = String::from("0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n");
    for i in 0..records {
        let _ = write!(text, "0\nLAYER\n2\nL{i}\n");
    }
    text.push_str("0\nENDTAB\n0\nENDSEC\n0\nEOF\n");
    let d = read(text.as_bytes(), "layers.dxf").unwrap();
    // The exact total, not a range: the layer list stops at 1,000,000 layers, the drawing's own
    // default layers counted among them, so a cap that truncates early or late fails as loudly as
    // none at all. The count is a literal on purpose -- if the constant changes, this test must fail
    // rather than follow it.
    assert_eq!(
        d.layers.len(),
        1_000_000,
        "the LAYER table must stop at exactly 1,000,000 layers in total, defaults included, reading {records} records, but kept {}",
        d.layers.len()
    );
}

#[test]
fn svg_and_png_export() {
    let d = sample();
    let svg = String::from_utf8(write(&d, "a.svg").unwrap()).unwrap();
    assert!(svg.starts_with("<svg") && svg.contains("polyline"));
    let png = write(&d, "a.png").unwrap();
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
fn exports_do_not_fade_locked_layers() {
    let drawing = |locked: bool, t: Transparency| {
        let mut d = Drawing::new_imperial();
        d.header.set_i64("LAYLOCKFADECTL", 50);
        d.layers.push(Layer { name: "Locked".into(), locked, ..Default::default() });
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) });
        d.add(&Space::Model, Common { layer: "Locked".into(), transparency: t, ..Common::default() }, line).unwrap();
        d
    };
    let locked = drawing(true, Transparency::ByLayer);
    let svg = String::from_utf8(write(&locked, "a.svg").unwrap()).unwrap();
    assert!(!svg.contains("opacity="), "{svg}");
    // An object's own transparency still exports.
    let own = String::from_utf8(write(&drawing(true, Transparency::Percent(50)), "a.svg").unwrap()).unwrap();
    assert!(own.contains("opacity="), "{own}");
    // The PNG of a locked layer's object matches the unlocked one.
    assert_eq!(write(&locked, "a.png").unwrap(), write(&drawing(false, Transparency::ByLayer), "a.png").unwrap());
}

fn view_box(svg: &str) -> String {
    let i = svg.find("viewBox=\"").map(|i| i + 9).unwrap_or(0);
    svg[i..].split('"').next().unwrap_or("").to_string()
}

#[test]
fn image_export_frames_window() {
    use cadcraft_geom::Bounds2;
    let d = sample();
    let win = Bounds2::new(Vec2::new(1.0, 2.0), Vec2::new(31.0, 22.0));
    // SVG: the viewBox is exactly the window (no margin); the default still fits the extents.
    let framed = String::from_utf8(write_framed(&d, "a.svg", Some(win)).unwrap()).unwrap();
    let plain = String::from_utf8(write(&d, "a.svg").unwrap()).unwrap();
    assert_eq!(view_box(&framed), "0 0 30.000000 20.000000");
    assert_ne!(view_box(&framed), view_box(&plain));
    assert_eq!(plain, String::from_utf8(write_framed(&d, "a.svg", None).unwrap()).unwrap());
    let ext = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default()).bounds;
    let m = ext.width().max(ext.height()) * 0.02;
    assert_eq!(view_box(&plain), format!("0 0 {:.6} {:.6}", ext.width() + 2.0 * m, ext.height() + 2.0 * m));
    // PNG: the window fills the 3:2 image exactly, centred.
    let v = png_view(&ext, 2400, 1600, Some(win));
    assert_eq!(v.center, Vec2::new(16.0, 12.0));
    assert!((v.scale - 80.0).abs() < 1e-9);
    assert_eq!(png_view(&ext, 2400, 1600, None), cadcraft_render::raster::View::fit(&ext, 2400, 1600, 0.05));
    let png_framed = write_framed(&d, "a.png", Some(win)).unwrap();
    assert_eq!(&png_framed[1..4], b"PNG");
    assert_ne!(png_framed, write(&d, "a.png").unwrap());
    // JPEG shows what PNG does.
    let jpeg_framed = write_framed(&d, "a.jpeg", Some(win)).unwrap();
    assert!(jpeg_framed.starts_with(&[0xff, 0xd8, 0xff]));
    assert_ne!(jpeg_framed, write(&d, "a.jpg").unwrap());
    // PDF: the window is fitted to the sheet instead of the extents.
    let pdf_framed = write_framed(&d, "a.pdf", Some(win)).unwrap();
    check_pdf(&pdf_framed);
    assert_ne!(pdf_framed, write(&d, "a.pdf").unwrap());
    // Non-image formats ignore the window.
    assert_eq!(write_framed(&d, "a.dxf", Some(win)).unwrap(), write(&d, "a.dxf").unwrap());
}

/// EXPORT is not a plot of the Model tab: a saved `*Active` tile twist does not turn it, in any
/// format (the PDF export once turned while SVG and PNG stayed unturned).
#[test]
fn exports_do_not_follow_the_model_view_twist() {
    let plain = sample();
    let mut twisted = plain.clone();
    twisted.vports.push(VportConfig {
        name: VportConfig::ACTIVE.to_string(),
        tiles: vec![VportTile { twist: std::f64::consts::FRAC_PI_2, center: Vec2::ZERO, ..VportTile::default() }],
    });
    for name in ["a.pdf", "a.png", "a.svg"] {
        assert_eq!(
            write_framed(&twisted, name, None).unwrap(),
            write_framed(&plain, name, None).unwrap(),
            "{name} ignores the saved Model view twist"
        );
    }
}

#[test]
fn hostile_export_window_is_an_error() {
    use cadcraft_geom::Bounds2;
    let d = sample();
    let raw = |x0: f64, y0: f64, x1: f64, y1: f64| Bounds2 { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) };
    let bad = [
        raw(f64::NAN, 0.0, 1.0, 1.0),
        raw(0.0, 0.0, f64::INFINITY, 1.0),
        raw(0.0, 0.0, 0.0, 1.0),                   // zero width
        raw(0.0, 0.0, 1.0, 0.0),                   // zero height
        raw(5.0, 0.0, 1.0, 1.0),                   // inverted
        raw(-1e300, -1e300, 1e300, 1e300),         // huge
        raw(1e11, 1e11, 1e11 + 1e-6, 1e11 + 1e-6), // vanishingly small next to its coordinates
        Bounds2::EMPTY,
    ];
    for w in bad {
        assert!(check_window(&w).is_err(), "{w:?}");
        for name in ["a.png", "a.svg", "a.pdf"] {
            assert!(write_framed(&d, name, Some(w)).is_err(), "{name} {w:?}");
        }
    }
    assert!(check_window(&raw(-1e6, -1e6, 1e6, 1e6)).is_ok());
    assert!(check_window(&raw(0.0, 0.0, 1e-3, 1e-3)).is_ok());
}

/// Read a PDF back (its structure checked by the reader) and return the first page's decoded
/// content.
fn check_pdf(bytes: &[u8]) -> String {
    assert!(String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(64)..]).trim_end().ends_with("%%EOF"));
    let doc = pdf_read::read(bytes);
    assert!(!doc.pages.is_empty());
    doc.content().to_string()
}

fn media_box(bytes: &[u8]) -> (f64, f64) {
    pdf_read::read(bytes).media()
}

/// The line widths (`w`) the content sets.
fn widths(content: &str) -> Vec<f64> {
    pdf_read::ops(content).iter().filter(|o| o.op == "w").filter_map(|o| o.nums.first().copied()).collect()
}

#[test]
fn pdf_model_fitted_to_sheet() {
    let d = sample();
    let bytes = plot(&d, &Space::Model, &serde_json::json!({"paper": "A4", "landscape": true})).unwrap();
    let content = check_pdf(&bytes);
    let (w, h) = media_box(&bytes);
    assert!((w - 841.89).abs() < 0.01 && (h - 595.276).abs() < 0.01, "A4 landscape in points: {w} x {h}");
    assert!(pdf_read::count(&content, "m") > 0 && pdf_read::count(&content, "l") > 0 && pdf_read::count(&content, "S") > 0);
    // Walls layer is red; colour 7 prints black.
    assert!(content.contains("1 0 0 RG"));
    assert!(content.contains("0 0 0 RG"));
    // Uncompressed output is plain text and also valid.
    let raw = plot(&d, &Space::Model, &serde_json::json!({"paper": "Letter", "compress": false, "landscape": false})).unwrap();
    let c2 = check_pdf(&raw);
    assert!(!pdf_read::read(&raw).pages[0].compressed);
    assert!(pdf_read::read(&bytes).pages[0].compressed);
    assert_eq!(media_box(&raw), (612.0, 792.0));
    assert!(pdf_read::clip_rect(&c2).is_some(), "clipped to the plot area: {c2}");
    // write() picks PDF by extension.
    assert!(write(&d, "x.pdf").unwrap().starts_with(b"%PDF"));
}

/// Paper sizes reach the PDF page: the bare B4/B5/B6 are the ISO sizes, the JIS ones are reachable
/// by their explicit names, and the Japanese postcards/envelopes/四六判 plot at theirs.
#[test]
fn pdf_plot_jis_and_japanese_paper_sizes() {
    let d = sample();
    for (name, w, h) in [
        ("B4", 708.66, 1000.63),
        ("B4 (ISO)", 708.66, 1000.63),
        ("B5", 498.90, 708.66),
        ("B5-iso", 498.90, 708.66),
        ("B6", 354.33, 498.90),
        ("B6 (ISO)", 354.33, 498.90),
        ("B4 (JIS)", 728.50, 1031.81),
        ("JIS B4", 728.50, 1031.81),
        ("B5 (JIS)", 515.91, 728.50),
        ("b5-jis", 515.91, 728.50),
        ("B6 (JIS)", 362.83, 515.91),
        ("Japanese Postcard", 283.46, 419.53),
        ("はがき", 283.46, 419.53),
        ("Japanese Double Postcard", 419.53, 566.93),
        ("往復はがき", 419.53, 566.93),
        ("Japanese Envelope #3", 340.16, 666.14),
        ("長形3号", 340.16, 666.14),
        ("Japanese Envelope Kaku #2", 680.31, 941.10),
        ("角形2号", 680.31, 941.10),
        ("四六判", 360.00, 532.91),
    ] {
        let bytes = plot(&d, &Space::Model, &serde_json::json!({"paper": name, "landscape": false})).unwrap();
        check_pdf(&bytes);
        let (got_w, got_h) = media_box(&bytes);
        assert!((got_w - w).abs() < 0.01 && (got_h - h).abs() < 0.01, "{name}: {got_w} x {got_h}, wanted {w} x {h}");
    }
    // The ambiguous bare postcard aliases are gone.
    assert!(plot(&d, &Space::Model, &serde_json::json!({"paper": "Postcard"})).is_err());
    assert!(plot(&d, &Space::Model, &serde_json::json!({"paper": "Double Postcard"})).is_err());
    // Existing ISO values and the unknown-name error are unchanged.
    let (w, h) = media_box(&plot(&d, &Space::Model, &serde_json::json!({"paper": "A3", "landscape": false})).unwrap());
    assert!((w - 841.89).abs() < 0.01 && (h - 1190.55).abs() < 0.01, "A3: {w} x {h}");
    assert!(plot(&d, &Space::Model, &serde_json::json!({"paper": "Z9"})).is_err());
}

#[test]
fn pdf_layout_one_to_one_with_viewport() {
    let mut d = sample();
    let paper = Space::Paper("Layout1".into());
    d.layouts[0].page.lineweights = true;
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(5.0, 2.5),
            view_height: 12.0,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    let bytes = plot(&d, &paper, &serde_json::json!({})).unwrap();
    let content = check_pdf(&bytes);
    // ANSI A landscape (inches → points).
    assert_eq!(media_box(&bytes), (792.0, 612.0));
    // Viewport border at 1:1: x from 1in to 9in = 72pt..648pt.
    let corner = |o: &pdf_read::Op| matches!(o.op.as_str(), "m" | "l") && (o.nums[0] - 72.0).abs() < 1e-6 && (o.nums[1] - 72.0).abs() < 1e-6;
    assert!(pdf_read::drawn(&content).iter().any(corner), "{content}");
    // Lineweights on: default 0.25 mm = 0.709 pt.
    assert!(widths(&content).iter().any(|w| (w - 0.709).abs() < 0.001), "{content}");
    let off = plot(&d, &paper, &serde_json::json!({"lineweights": false})).unwrap();
    assert!(widths(&check_pdf(&off)).contains(&0.0));
    assert!(plot(&d, &Space::Paper("Nope".into()), &serde_json::json!({})).is_err());
    assert!(plot(&d, &paper, &serde_json::json!({"paper": "Z9"})).is_err());
}

#[test]
fn pdf_hostile_options_and_empty() {
    let d = Drawing::new_metric();
    let bytes = plot(&d, &Space::Model, &serde_json::json!({})).unwrap();
    check_pdf(&bytes);
    let (w, h) = media_box(&bytes);
    assert!((w - 841.89).abs() < 0.01 && (h - 595.276).abs() < 0.01, "metric default is A4 landscape");
    let s = sample();
    for o in [
        serde_json::json!({"width": 1e308, "height": -5}),
        serde_json::json!({"width": 1e308, "height": 1e308, "scale": 1e308, "fit": false}),
        serde_json::json!({"scale": -1, "fit": false, "title": "a(b)\\c\u{e9}"}),
        serde_json::json!(null),
        serde_json::json!([1, 2]),
    ] {
        check_pdf(&plot(&s, &Space::Model, &o).unwrap());
    }
}

/// The view a drawing was saved at is the `*ACTIVE` VPORT record's centre and height, repeated in
/// the `$VIEWCTR`/`$VIEWSIZE` header pair. It used to be dropped on read and replaced on write by
/// a fit of the geometry extents, so a drawing with far-off geometry opened hundreds of times too
/// far out, and a conversion replaced wherever the drawing had been left (#1602).
#[test]
fn dxf_keeps_the_view_the_drawing_was_saved_at() {
    const SAVED: &str = "\
0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n9\n$VIEWCTR\n10\n50.0\n20\n50.0\n30\n0.0\n9\n$VIEWSIZE\n40\n20.0\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVPORT\n0\nVPORT\n2\n*ACTIVE\n70\n0\n10\n0.0\n20\n0.0\n11\n1.0\n21\n1.0\n\
12\n50.0\n22\n50.0\n40\n20.0\n41\n1.5\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0.0\n20\n0.0\n30\n0.0\n11\n100.0\n21\n60.0\n31\n0.0\n\
0\nLINE\n8\n0\n10\n5000000.0\n20\n5000000.0\n30\n0.0\n11\n5000100.0\n21\n5000060.0\n31\n0.0\n0\nENDSEC\n0\nEOF\n";

    // The stored view survives the read, far-away geometry and all: the extents here are
    // 5 000 100 x 5 000 060, a fit of which is 275 000 times the height the drawing was saved at.
    let d = read_dxf(SAVED.as_bytes()).unwrap();
    assert_eq!(d.header.saved_view(), Some((Vec2::new(50.0, 50.0), 20.0)));
    assert!(d.extents(&Space::Model).max.x > 5e6, "the far-off line is read too");

    // And writing the drawing back keeps it, in both places a reader looks.
    let text = write_dxf(&d);
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.header.saved_view(), Some((Vec2::new(50.0, 50.0), 20.0)));
    let active = text.replace("\r\n", "\n");
    let active = active.split("*Active").nth(1).unwrap_or_default();
    for group in ["\n 12\n50", "\n 22\n50", "\n 40\n20"] {
        assert!(active.contains(group), "the *ACTIVE record keeps {group:?}: {}", &active[..active.len().min(400)]);
    }

    // A drawing that stores no view is still written on its extents.
    let mut plain = d.clone();
    plain.header.vars.remove("VIEWCTR");
    plain.header.vars.remove("VIEWSIZE");
    assert_eq!(plain.header.saved_view(), None);
    let fitted = read_dxf(write_dxf(&plain).as_bytes()).unwrap();
    let (center, height) = fitted.header.saved_view().unwrap();
    assert!(center.x > 2.4e6 && height > 5e6, "the extents fit: {center:?} {height}");

    // That fit covers the width as well: a wide, flat drawing opened on its height alone would
    // show a sliver of it, and a drawing with no height at all would have no view.
    let mut wide = cadcraft_doc::Drawing::new_metric();
    for (a, b) in [([0.0, 0.0], [100.0, 10.0]), ([0.0, 10.0], [100.0, 10.0])] {
        let line = cadcraft_doc::Line { a: Vec3::new(a[0], a[1], 0.0), b: Vec3::new(b[0], b[1], 0.0) };
        wide.add(&Space::Model, cadcraft_doc::Common::default(), EntityKind::Line(line)).unwrap();
    }
    let back = read_dxf(write_dxf(&wide).as_bytes()).unwrap();
    let (_, height) = back.header.saved_view().unwrap();
    assert!(height > 60.0, "a 100 x 10 drawing needs more than its height: {height}");

    let mut flat = cadcraft_doc::Drawing::new_metric();
    let line = cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) };
    flat.add(&Space::Model, cadcraft_doc::Common::default(), EntityKind::Line(line)).unwrap();
    let back = read_dxf(write_dxf(&flat).as_bytes()).unwrap();
    let (_, height) = back.header.saved_view().unwrap();
    assert!(height > 60.0, "a horizontal line needs a view with width in it: {height}");
}

/// A `*ACTIVE` record that leaves its view centre out (no 12/22) is not a view: `$VIEWCTR` and
/// `$VIEWSIZE` stay, rather than being replaced by the zero the missing groups read as.
#[test]
fn a_viewport_record_without_a_centre_keeps_the_header_view() {
    const NO_CENTRE: &str = "\
0\nSECTION\n2\nHEADER\n9\n$VIEWCTR\n10\n50.0\n20\n50.0\n9\n$VIEWSIZE\n40\n20.0\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVPORT\n0\nVPORT\n2\n*ACTIVE\n70\n0\n10\n0.0\n20\n0.0\n11\n1.0\n21\n1.0\n\
40\n99.0\n0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0.0\n20\n0.0\n11\n9.0\n21\n9.0\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(NO_CENTRE.as_bytes()).unwrap();
    assert_eq!(d.header.saved_view(), Some((Vec2::new(50.0, 50.0), 20.0)), "the header pair is kept");
}

/// The saved view is the first `*ACTIVE` record's even when that record's tile rectangle is
/// unusable: the next `*ACTIVE` record is a second tile, not the first again (#2837 review).
#[test]
fn the_first_active_record_gives_the_view_even_with_an_unusable_tile() {
    const TWO: &str = "\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVPORT\n\
0\nVPORT\n2\n*ACTIVE\n70\n0\n10\n0.0\n20\n0.0\n11\n0.0\n21\n0.0\n12\n50.0\n22\n50.0\n40\n20.0\n\
0\nVPORT\n2\n*ACTIVE\n70\n0\n10\n0.0\n20\n0.0\n11\n1.0\n21\n1.0\n12\n900.0\n22\n900.0\n40\n5.0\n\
0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0.0\n20\n0.0\n11\n9.0\n21\n9.0\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(TWO.as_bytes()).unwrap();
    assert_eq!(d.header.saved_view(), Some((Vec2::new(50.0, 50.0), 20.0)), "the first record's view");
}

/// A tiled drawing need not hold a saved view: `-VPORTS` splits the current view into tiles and
/// sets none. The first tile's own view is then the only one there is, and must not be replaced
/// by the extents fallback `vport_table` computes for a drawing with no view (noted in review).
#[test]
fn a_tiled_drawing_with_no_saved_view_keeps_its_first_tiles_view() {
    let mut d = sample();
    let tile = |min: Vec2, max: Vec2, center: Vec2| VportTile { min, max, center, height: 10.0, aspect: 1.0, twist: 0.0 };
    d.vports.push(VportConfig {
        name: VportConfig::ACTIVE.to_string(),
        tiles: vec![tile(Vec2::ZERO, Vec2::new(0.5, 1.0), Vec2::new(1.0, 1.0)), tile(Vec2::new(0.5, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 2.0))],
    });
    assert_eq!(d.header.saved_view(), None, "the drawing holds no saved view");

    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    let active = back.vports.iter().find(|c| c.is_active()).expect("the tiled configuration is kept");
    assert_eq!(active.tiles.len(), 2, "both tiles are written: {:?}", active.tiles);
    assert_eq!(active.tiles[0].center, Vec2::new(1.0, 1.0), "the first tile keeps its own view");
    assert_eq!(active.tiles[0].height, 10.0, "and its own height");
    assert_eq!(active.tiles[1].center, Vec2::new(2.0, 2.0), "the second tile keeps its own view");
    // The read takes the header's view from that first record, so it is the tile's view and not
    // the extents fit the writer would otherwise have put there.
    assert_eq!(back.header.saved_view(), Some((Vec2::new(1.0, 1.0), 10.0)), "read from the first tile");
}

/// Updating the saved view of a drawing that has several model-space tiles survives a round
/// trip. The write put the new view in HEADER but emitted the stored tiles unchanged, and the
/// read takes its view from the first `*ACTIVE` record, so the update was read back as the old
/// view (noted in review of #1602).
#[test]
fn a_saved_view_set_on_a_tiled_drawing_survives_a_round_trip() {
    let mut d = sample();
    // Two tiles side by side, the first the current one, each with its own old view.
    let tile = |min: Vec2, max: Vec2, center: Vec2| VportTile { min, max, center, height: 10.0, aspect: 1.0, twist: 0.0 };
    d.vports.push(VportConfig {
        name: VportConfig::ACTIVE.to_string(),
        tiles: vec![tile(Vec2::ZERO, Vec2::new(0.5, 1.0), Vec2::new(1.0, 1.0)), tile(Vec2::new(0.5, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 2.0))],
    });
    d.header.set_saved_view(Vec2::new(70.0, 80.0), 30.0);

    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(back.header.saved_view(), Some((Vec2::new(70.0, 80.0), 30.0)), "the view that was set is the one read back");
    // The tiled configuration is still there, and the first tile keeps its own half of the screen.
    let active = back.vports.iter().find(|c| c.is_active()).expect("the tiled configuration is kept");
    assert_eq!(active.tiles.len(), 2, "both tiles are written: {:?}", active.tiles);
    assert_eq!(active.tiles[0].max, Vec2::new(0.5, 1.0), "the first tile keeps its rectangle");
    assert_eq!(active.tiles[1].center, Vec2::new(2.0, 2.0), "and the second tile keeps its own view");
}

/// A first `*ACTIVE` record can hold a usable view (12/22 centre, 40 height) with a tile
/// rectangle that is not usable. The record used to be dropped whole before the view was read,
/// so a file whose header carries no view opened on the extent fit rather than where it was
/// saved (noted in review of #1602).
#[test]
fn a_viewport_record_with_a_bad_tile_still_gives_its_view() {
    // No `$VIEWCTR`/`$VIEWSIZE`, and a tile whose corners are equal (10/11 both 0,0), so the
    // rectangle is unusable while the view is not: centre 50,50 and height 20.
    const BAD_TILE: &str = "\
0\nSECTION\n2\nHEADER\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVPORT\n0\nVPORT\n2\n*ACTIVE\n70\n0\n10\n0.0\n20\n0.0\n11\n0.0\n21\n0.0\n\
12\n50.0\n22\n50.0\n40\n20.0\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0.0\n20\n0.0\n11\n9.0\n21\n9.0\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(BAD_TILE.as_bytes()).unwrap();
    assert_eq!(d.header.saved_view(), Some((Vec2::new(50.0, 50.0), 20.0)), "the view the record holds is read");
    // The unusable rectangle is still refused, so the split did not make the tile permissive.
    assert!(d.vports.iter().all(|c| c.tiles.is_empty()), "the tile itself is not kept: {:?}", d.vports);

    // And a record with no usable view either leaves the header alone, as before.
    const NEITHER: &str = "\
0\nSECTION\n2\nHEADER\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nVPORT\n0\nVPORT\n2\n*ACTIVE\n70\n0\n10\n0.0\n20\n0.0\n11\n0.0\n21\n0.0\n\
12\n50.0\n22\n50.0\n40\n0.0\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0.0\n20\n0.0\n11\n9.0\n21\n9.0\n0\nENDSEC\n0\nEOF\n";
    let neither = read_dxf(NEITHER.as_bytes()).unwrap();
    assert_eq!(neither.header.saved_view(), None, "a zero height is not a view, so the header keeps none");
}

#[test]
fn dxf_roundtrips_page_setup() {
    let mut d = sample();
    let a3 = cadcraft_render::paper_size("A3").unwrap();
    {
        let p = &mut d.layouts[0].page;
        p.paper = a3.name.into();
        p.width_mm = a3.width_mm;
        p.height_mm = a3.height_mm;
        p.landscape = false;
        p.margins_mm = [5.0, 6.0, 7.0, 8.0];
    }
    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    let p = &back.layout("Layout1").unwrap().page;
    assert_eq!((p.width_mm, p.height_mm, p.landscape), (297.0, 420.0, false));
    assert_eq!(p.margins_mm, [5.0, 6.0, 7.0, 8.0]);
    assert_eq!(p.paper, a3.name);
}

/// The file has a turned sheet's margins on the unturned media: a layout of a landscape plot has
/// its lower-left limits at minus the top and left margins (groups 43 and 40).
#[test]
fn dxf_turns_the_margins_with_the_sheet() {
    let sheet = [20.0, 6.0, 7.0, 8.0];
    // The groups holding the sheet's left, bottom, right and top margins at each rotation.
    for (rotation, codes) in [(0, [40, 41, 42, 43]), (1, [43, 40, 41, 42]), (2, [42, 43, 40, 41]), (3, [41, 42, 43, 40])] {
        let mut d = sample();
        let p = &mut d.layouts[0].page;
        (p.width_mm, p.height_mm, p.landscape) = (297.0, 420.0, rotation % 2 == 1);
        p.file_paper = Some((297.0, 420.0, rotation));
        p.margins_mm = sheet;
        let text = write_dxf(&d);
        let layout = text.split("AcDbPlotSettings").find(|s| s.contains("AcDbLayout") && s.contains("Layout1")).unwrap();
        let lines: Vec<&str> = layout.lines().map(str::trim).skip(1).collect();
        let group = |code: i32| lines.chunks(2).find(|t| t[0] == code.to_string()).unwrap()[1].parse::<f64>().unwrap();
        assert_eq!(group(73), rotation as f64);
        assert_eq!(codes.map(group), sheet, "rotation {rotation}");
        let back = read_dxf(text.as_bytes()).unwrap();
        assert_eq!(back.layout("Layout1").unwrap().page.margins_mm, sheet, "rotation {rotation}");
    }
}

/// A layout without a paper size (groups 44, 45), or without a rotation, doesn't say which turn
/// the writer gives it: an edited margin still reads back on its side, on the same sheet.
#[test]
fn an_edited_margin_survives_a_layout_without_its_paper_size() {
    for (name, rotation, dropped) in [("A3", 2, &["44", "45"][..]), ("A3", 3, &["44", "45"]), ("A3 (420.00 x 297.00 MM)", 0, &["44", "45", "73"])] {
        let mut d = sample();
        let p = &mut d.layouts[0].page;
        (p.width_mm, p.height_mm, p.landscape) = (297.0, 420.0, rotation % 2 == 1);
        p.paper = name.into();
        p.file_paper = Some((297.0, 420.0, rotation));
        p.margins_mm = [20.0, 6.0, 7.0, 8.0];
        let text = write_dxf(&d);
        let lines: Vec<&str> = text.lines().collect();
        let pairs: Vec<&[&str]> = lines.chunks(2).collect();
        let layout = pairs.windows(2).position(|w| w[0][1] == "AcDbLayout" && w[1][1] == "Layout1").unwrap();
        let start = pairs[..layout].iter().rposition(|p| p[1] == "AcDbPlotSettings").unwrap();
        let cut = pairs.iter().enumerate().filter(|(i, p)| !((start..layout).contains(i) && dropped.contains(&p[0].trim())));
        let text: String = cut.map(|(_, p)| p.join("\r\n") + "\r\n").collect();
        let mut d = read_dxf(text.as_bytes()).unwrap();
        let p = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        assert!(p.file_paper.is_none(), "{name}, rotation {rotation}: no paper size");
        p.margins_mm[0] += 1.0;
        let (margins, landscape) = (p.margins_mm, p.landscape);
        let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
        let p = &back.layout("Layout1").unwrap().page;
        assert_eq!((p.margins_mm, p.landscape), (margins, landscape), "{name}, rotation {rotation}");
    }
}

/// Groups 44, 45 and 73 of a layout's AcDbPlotSettings in DXF text.
fn plot_paper_groups(dxf: &str, layout: &str) -> (f64, f64, i64) {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect();
    let name = pairs.windows(2).position(|w| w[0] == ("100", "AcDbLayout") && w[1] == ("1", layout)).unwrap_or_else(|| panic!("no LAYOUT {layout}"));
    let start = pairs[..name].iter().rposition(|p| *p == ("100", "AcDbPlotSettings")).unwrap();
    let get = |code: &str| pairs[start..name].iter().find(|p| p.0 == code).map(|p| p.1).unwrap();
    (get("44").parse().unwrap(), get("45").parse().unwrap(), get("73").parse().unwrap())
}

#[test]
fn landscape_media_keeps_its_size_order_and_rotation() {
    crate::dwg_worker::allow_in_process();
    // A media defined wider than tall, as ZWCAD and AutoCAD name it (#1463).
    let media = "ISO full bleed A3 (420.00 x 297.00 MM)";
    for (landscape, rotation) in [(true, 0), (false, 1)] {
        let mut d = sample();
        {
            let p = &mut d.layouts[0].page;
            p.paper = media.into();
            p.width_mm = 297.0;
            p.height_mm = 420.0;
            p.landscape = landscape;
        }
        let dxf = write_dxf(&d);
        assert_eq!(plot_paper_groups(&dxf, "Layout1"), (420.0, 297.0, rotation), "DXF, landscape {landscape}");
        let r = read_dxf(dxf.as_bytes()).unwrap();
        let p = &r.layout("Layout1").unwrap().page;
        assert_eq!((p.width_mm, p.height_mm, p.landscape), (297.0, 420.0, landscape), "DXF read back");
        assert_eq!(p.paper, media);

        let dwg = write(&d, "t.dwg").unwrap();
        let back = String::from_utf8_lossy(&craft_dwg::dwg_to_dxf(&dwg).unwrap()).into_owned();
        assert_eq!(plot_paper_groups(&back, "Layout1"), (420.0, 297.0, rotation), "DWG, landscape {landscape}");
        let r = read(&dwg, "t.dwg").unwrap();
        let p = &r.layout("Layout1").unwrap().page;
        assert_eq!((p.width_mm, p.height_mm, p.landscape), (297.0, 420.0, landscape), "DWG read back");
    }
}

/// A file's own groups 44, 45 and 73 are written back unchanged, in DXF and DWG, whether they
/// follow ZWCAD's convention (the media's size, no turn) or AutoCAD's (a portrait size and a
/// quarter turn) for a media named wider than tall. Once the page setup changes, they no
/// longer describe it and the size and rotation are derived again.
#[test]
fn a_files_own_paper_groups_are_written_back() {
    crate::dwg_worker::allow_in_process();
    let set = |dxf: &str, (w, h, r): (f64, f64, i64)| -> String {
        let mut lines: Vec<String> = dxf.lines().map(String::from).collect();
        let name = (0..lines.len() - 3)
            .find(|&i| {
                lines[i].trim() == "100" && lines[i + 1].trim() == "AcDbLayout" && lines[i + 2].trim() == "1" && lines[i + 3].trim() == "Layout1"
            })
            .unwrap();
        let start = (0..name).rev().find(|&i| lines[i].trim() == "100" && lines[i + 1].trim() == "AcDbPlotSettings").unwrap();
        for i in (start..name).step_by(2) {
            match lines[i].trim() {
                "44" => lines[i + 1] = w.to_string(),
                "45" => lines[i + 1] = h.to_string(),
                "73" => lines[i + 1] = r.to_string(),
                _ => {}
            }
        }
        lines.join("\n")
    };
    // (media, groups as the program wrote them, portrait size and landscape CADCraft reads)
    let cases = [
        ("ISO full bleed A3 (420.00 x 297.00 MM)", (420.0, 297.0, 0), (297.0, 420.0, true)),
        ("ISO A4 (297.00 x 210.00 MM)", (210.0, 297.0, 1), (210.0, 297.0, true)),
        ("ISO A4 (297.00 x 210.00 MM)", (210.0, 297.0, 0), (210.0, 297.0, false)),
    ];
    for (media, groups, (pw, ph, landscape)) in cases {
        let mut d = sample();
        d.layouts[0].page.paper = media.into();
        let file = set(&write_dxf(&d), groups);
        let r = read_dxf(file.as_bytes()).unwrap();
        let p = &r.layout("Layout1").unwrap().page;
        assert_eq!((p.width_mm, p.height_mm, p.landscape), (pw, ph, landscape), "{media} {groups:?} read");
        assert_eq!(plot_paper_groups(&write_dxf(&r), "Layout1"), groups, "{media} {groups:?} DXF");
        let dwg = write(&r, "t.dwg").unwrap();
        let back = String::from_utf8_lossy(&craft_dwg::dwg_to_dxf(&dwg).unwrap()).into_owned();
        assert_eq!(plot_paper_groups(&back, "Layout1"), groups, "{media} {groups:?} DWG");
        let r = read(&dwg, "t.dwg").unwrap();
        assert_eq!(plot_paper_groups(&write_dxf(&r), "Layout1"), groups, "{media} {groups:?} DWG read and saved again");
    }
    // Turned in CADCraft after reading: the stored groups no longer apply.
    let mut d = sample();
    d.layouts[0].page.paper = "ISO full bleed A3 (420.00 x 297.00 MM)".into();
    let mut r = read_dxf(set(&write_dxf(&d), (420.0, 297.0, 0)).as_bytes()).unwrap();
    r.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.landscape = false;
    assert_eq!(plot_paper_groups(&write_dxf(&r), "Layout1"), (420.0, 297.0, 1), "portrait after the change");
    // A plot rotation the DXF Reference doesn't define (0-3) reads as not rotated and is written
    // back as 0, not as read (#2028 review).
    let r = read_dxf(set(&write_dxf(&d), (210.0, 297.0, 99)).as_bytes()).unwrap();
    assert_eq!(plot_paper_groups(&write_dxf(&r), "Layout1").2, 0, "an undefined rotation is not written back");
}

#[test]
fn portrait_media_is_written_as_before() {
    let mut d = sample();
    {
        let p = &mut d.layouts[0].page;
        p.paper = "ISO A3 (297.00 x 420.00 MM)".into();
        p.width_mm = 297.0;
        p.height_mm = 420.0;
        p.landscape = true;
    }
    assert_eq!(plot_paper_groups(&write_dxf(&d), "Layout1"), (297.0, 420.0, 1));
}

// ---------------------------------------------------------------------------------------------
// Round trips of styles, overrides, associativity, constraints and tables.

fn dim(kind: DimKind, p13: Vec3, p14: Vec3) -> Dimension {
    Dimension {
        kind,
        defpt: Vec3::new(p13.x, p13.y - 2.0, 0.0),
        text_mid: Vec3::ZERO,
        p13,
        p14,
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    }
}

fn first<T>(d: &Drawing, f: impl Fn(&EntityKind) -> Option<T>) -> T {
    d.model.iter().find_map(|e| f(&e.kind)).expect("entity")
}

fn roundtrip(d: &Drawing) -> Drawing {
    read_dxf(write_dxf(d).as_bytes()).unwrap()
}

#[test]
fn viewport_frozen_layers_roundtrip() {
    let mut d = sample();
    let paper = Space::Paper("Layout1".into());
    let vp = |id: u32, frozen: Vec<String>| {
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(5.0, 2.5),
            view_height: 12.0,
            id,
            locked: true,
            frozen_layers: frozen,
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        })
    };
    d.add(&paper, Common::default(), vp(2, vec!["Walls".into(), "A B".into()])).unwrap();
    d.add(&paper, Common::default(), vp(3, Vec::new())).unwrap();
    let back = roundtrip(&d);
    let frozen: Vec<(u32, Vec<String>)> = back
        .layouts
        .iter()
        .flat_map(|l| l.entities.iter())
        .filter_map(|e| match &e.kind {
            EntityKind::Viewport(v) => Some((v.id, v.frozen_layers.clone())),
            _ => None,
        })
        .collect();
    assert!(frozen.contains(&(2, vec!["Walls".to_string(), "A B".to_string()])), "{frozen:?}");
    assert!(frozen.contains(&(3, Vec::new())), "{frozen:?}");
}

/// `Layout1` with viewports 1 (the sheet), 2 and 3, written to DXF and read back with the id (69)
/// of every viewport `blank` names replaced by -1 (ZWCAD's "unknown"): the ids and widths read.
fn viewport_ids_read_back(blank: impl Fn(&str) -> bool) -> (Drawing, Vec<(u32, f64)>) {
    viewport_ids_read_back_as(blank, "-1")
}

/// [`viewport_ids_read_back`], with `value` in place of the id of every viewport `blank` names.
fn viewport_ids_read_back_as(blank: impl Fn(&str) -> bool, value: &str) -> (Drawing, Vec<(u32, f64)>) {
    let mut d = sample();
    let paper = Space::Paper("Layout1".into());
    for (id, w) in [(1, 420.0), (2, 8.0), (3, 4.0)] {
        let vp = Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: w,
            height: 6.0,
            view_center: Vec2::new(5.0, 4.0),
            view_height: 6.0,
            id,
            ..Viewport::default()
        };
        d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    }
    let text = write_dxf(&d);
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    for i in (0..lines.len() - 1).step_by(2) {
        if lines[i].trim() == "69" && blank(lines[i + 1].trim()) {
            lines[i + 1] = value.into();
        }
    }
    let back = read_dxf(lines.join("\n").as_bytes()).unwrap();
    let ids =
        back.layouts[0].entities.iter().filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some((v.id, v.width)) } else { None }).collect();
    (back, ids)
}

/// ZWCAD writes every VIEWPORT with id (69) -1: they are numbered in file order, the first being
/// the paper-space viewport, so saving adds no second sheet viewport (#1463).
#[test]
fn viewport_ids_unknown_are_numbered_in_order() {
    let (back, ids) = viewport_ids_read_back(|_| true);
    assert_eq!(ids, [(1, 420.0), (2, 8.0), (3, 4.0)]);
    assert!(!write_dxf(&back).contains("PAPERVIEW"), "the layout already has its paper-space viewport");
}

/// A layout that mixes known ids with -1 is left alone: the known ids stay, the unknown one reads
/// as 0 (not numbered), as before #1463.
#[test]
fn viewport_ids_mixed_are_kept() {
    let (back, ids) = viewport_ids_read_back(|v| v == "2");
    assert_eq!(ids, [(1, 420.0), (0, 8.0), (3, 4.0)]);
    assert!(!write_dxf(&back).contains("PAPERVIEW"), "viewport 1 is still the sheet");
}

/// Only the sheet's id is unknown: no viewport has id 1, so the first one, the sheet, gets it
/// and saving adds no second sheet (#1463).
#[test]
fn viewport_ids_unknown_sheet_becomes_one() {
    let (back, ids) = viewport_ids_read_back(|v| v == "1");
    assert_eq!(ids, [(1, 420.0), (2, 8.0), (3, 4.0)]);
    assert!(!write_dxf(&back).contains("PAPERVIEW"), "the first viewport is the sheet");
}

/// Group 69 is a 16-bit code: an id outside 1..=32767 reads as unknown (0), and is never truncated
/// into a real id (4294967297 would become a second id 1, a second paper-space viewport).
#[test]
fn viewport_ids_out_of_range_read_as_unknown() {
    for bad in ["4294967297", "65537", "32768"] {
        let (_, ids) = viewport_ids_read_back_as(|v| v == "2", bad);
        assert_eq!(ids, [(1, 420.0), (0, 8.0), (3, 4.0)], "69 = {bad}");
    }
    let (_, ids) = viewport_ids_read_back_as(|v| v == "2", "32767");
    assert_eq!(ids, [(1, 420.0), (32767, 8.0), (3, 4.0)]);
}

/// A layout whose only viewport has id 0 (entmake, MCP): the writer adds the PAPERVIEW sheet ahead
/// of it and the reader drops that sheet again. The id-0 viewport must not be numbered 1, or the
/// next save takes it as the sheet and the generated sheet is lost (#2107).
#[test]
fn viewport_id_zero_keeps_implicit_sheet_across_saves() {
    let mut d = sample();
    let vp = Viewport {
        center: Vec3::new(5.0, 4.0, 0.0),
        width: 8.0,
        height: 6.0,
        view_center: Vec2::new(5.0, 4.0),
        view_height: 6.0,
        id: 0,
        ..Viewport::default()
    };
    d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    let first = write_dxf(&d);
    assert!(first.contains("PAPERVIEW"), "the writer adds the sheet");
    let back = read_dxf(first.as_bytes()).unwrap();
    let ids: Vec<u32> =
        back.layouts[0].entities.iter().filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some(v.id) } else { None }).collect();
    assert_eq!(ids, [0], "the dropped sheet is not replaced by numbering the id-0 viewport");
    let second = write_dxf(&back);
    let lines: Vec<&str> = second.lines().map(str::trim).collect();
    let sheet = lines.iter().position(|l| *l == "PAPERVIEW").expect("the second save still generates the sheet");
    let vp0 = (0..lines.len() - 1).find(|i| lines[*i] == "69" && lines[i + 1] == "0").expect("the id-0 viewport is written");
    assert!(sheet < vp0, "the generated sheet comes first");
}

/// The same for a layout written as a `*Paper_SpaceN` block (not the active one) whose PAPERVIEW
/// sheet lost its owner group (330): the sheet still belongs to the block's layout, as
/// `place_blocks` puts the block's other entities there, so that layout is left alone too.
#[test]
fn viewport_id_zero_in_paper_block_keeps_implicit_sheet_without_owner() {
    let mut d = sample();
    d.layouts.push(Layout::new("Layout2", 2));
    let vp = Viewport {
        center: Vec3::new(5.0, 4.0, 0.0),
        width: 8.0,
        height: 6.0,
        view_center: Vec2::new(5.0, 4.0),
        view_height: 6.0,
        id: 0,
        ..Viewport::default()
    };
    d.add(&Space::Paper("Layout2".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    let first = write_dxf(&d);
    let lines: Vec<&str> = first.lines().collect();
    let sheet = lines.iter().position(|l| l.trim() == "PAPERVIEW").expect("the writer adds the sheet");
    let start = (0..sheet).rev().find(|i| lines[*i].trim() == "0" && lines[i + 1].trim() == "VIEWPORT").unwrap();
    let owner = (start..sheet).find(|i| lines[*i].trim() == "330").expect("the sheet has an owner");
    assert!(lines[start..sheet].iter().any(|l| l.trim().eq_ignore_ascii_case("*Paper_Space0") || l.trim() == "AcDbViewport"), "sheet record found");
    let stripped: String = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != owner && *i != owner + 1)
        .map(|(_, l)| {
            format!(
                "{l}
"
            )
        })
        .collect();
    assert!(stripped.contains("*Paper_Space0"), "the second layout is a paper-space block");
    let back = read_dxf(stripped.as_bytes()).unwrap();
    let l2 = back.layouts.iter().find(|l| l.name == "Layout2").expect("Layout2");
    let ids: Vec<u32> = l2.entities.iter().filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some(v.id) } else { None }).collect();
    assert_eq!(ids, [0], "the dropped sheet of Layout2 is not replaced by numbering its id-0 viewport");
    assert!(write_dxf(&back).contains("PAPERVIEW"), "the second save still generates the sheet");
}

/// `d` as an R2018 DXF (frozen viewport layers in group 331).
fn dxf_2018(d: &Drawing) -> String {
    let opts = SaveOptions { version: Some(Version::R2018), binary: false };
    String::from_utf8(write_with(d, "t.dxf", &opts).unwrap()).unwrap()
}

/// A layout with viewport 2 frozen on `Walls` and `A B` (both real layers), and its written DXF as
/// (code, value) pairs.
fn frozen_vp_dxf() -> (Drawing, Vec<(String, String)>) {
    let mut d = sample();
    d.layers.push(Layer { name: "A B".into(), ..Layer::default() });
    let paper = Space::Paper("Layout1".into());
    let vp = EntityKind::Viewport(Viewport {
        center: Vec3::new(5.0, 4.0, 0.0),
        width: 8.0,
        height: 6.0,
        view_center: Vec2::new(5.0, 2.5),
        view_height: 12.0,
        id: 2,
        locked: false,
        frozen_layers: vec!["Walls".into(), "A B".into()],
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        from_below: false,
        extra: Vec::new(),
        twist: 0.0,
    });
    d.add(&paper, Common::default(), vp).unwrap();
    let text = dxf_2018(&d);
    (d, pairs(&text))
}

/// The (code, value) pairs of DXF text.
fn pairs(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).map(|c| (c[0].trim().to_string(), c.get(1).copied().unwrap_or("").to_string())).collect()
}

/// The pair range of the VIEWPORT record whose group 69 is `id`.
fn vp_record(p: &[(String, String)], id: &str) -> std::ops::Range<usize> {
    let starts: Vec<usize> = (0..p.len()).filter(|&i| p[i].0 == "0").collect();
    for w in starts.windows(2) {
        let r = w[0]..w[1];
        if p[w[0]].1 == "VIEWPORT" && p[r.clone()].iter().any(|(c, v)| c == "69" && v.trim() == id) {
            return r;
        }
    }
    panic!("no VIEWPORT {id}");
}

fn layer_handle(p: &[(String, String)], name: &str) -> String {
    let starts: Vec<usize> = (0..p.len()).filter(|&i| p[i].0 == "0").collect();
    for w in starts.windows(2) {
        let rec = &p[w[0]..w[1]];
        if rec[0].1 == "LAYER" && rec.iter().any(|(c, v)| c == "2" && v == name) {
            return rec.iter().find(|(c, _)| c == "5").unwrap().1.clone();
        }
    }
    panic!("no LAYER {name}");
}

fn viewport_frozen(d: &Drawing, id: u32) -> Vec<String> {
    d.layouts
        .iter()
        .flat_map(|l| l.entities.iter())
        .find_map(|e| match &e.kind {
            EntityKind::Viewport(v) if v.id == id => Some(v.frozen_layers.clone()),
            _ => None,
        })
        .expect("viewport")
}

fn join(p: &[(String, String)]) -> String {
    p.iter()
        .map(|(c, v)| {
            format!(
                "{c}
{v}
"
            )
        })
        .collect()
}

/// The group 331 values of viewport 2's record.
fn frozen_331(p: &[(String, String)]) -> Vec<String> {
    p[vp_record(p, "2")].iter().filter(|(c, _)| c == "331").map(|(_, v)| v.trim().to_string()).collect()
}

#[test]
fn viewport_frozen_layers_written_as_331_handles() {
    // Real layers go out as handles only, before group 90.
    let (_, p) = frozen_vp_dxf();
    assert_eq!(frozen_331(&p), [layer_handle(&p, "Walls"), layer_handle(&p, "A B")]);
    let rec = &p[vp_record(&p, "2")];
    assert!(!rec.iter().any(|(c, v)| c == "1000" && v == "VPFROZEN"), "no xdata for layers with a handle");
    assert!(rec.iter().position(|(c, _)| c == "331") < rec.iter().position(|(c, _)| c == "90"));
    // An R2000 DXF holds them in group 341, as the DXF 2000 Reference has them.
    let (d, _) = frozen_vp_dxf();
    let p = pairs(&write_dxf(&d));
    let h341: Vec<String> = p[vp_record(&p, "2")].iter().filter(|(c, _)| c == "341").map(|(_, v)| v.clone()).collect();
    assert_eq!(h341, [layer_handle(&p, "Walls"), layer_handle(&p, "A B")]);
    assert!(frozen_331(&p).is_empty());
}

#[test]
fn viewport_frozen_layers_read_from_331_or_341_once_each() {
    let (_, p) = frozen_vp_dxf();
    let r = vp_record(&p, "2");
    // 341 instead of 331, then Walls again in 331 and a handle that names no layer.
    let mut q = p.clone();
    for t in &mut q[r.clone()] {
        if t.0 == "331" {
            t.0 = "341".into();
        }
    }
    q.splice(r.end..r.end, [("331".into(), "FFFFF".into()), ("331".into(), layer_handle(&p, "Walls"))]);
    // A 331 inside another application's `102 {…}` group isn't a frozen layer.
    let app = [("102".into(), "{ACAD_OTHER".into()), ("331".into(), layer_handle(&p, "0")), ("102".into(), "}".into())];
    q.splice(r.start + 2..r.start + 2, app);
    let back = read_dxf(join(&q).as_bytes()).unwrap();
    assert_eq!(viewport_frozen(&back, 2), ["Walls", "A B"]);
}

#[test]
fn viewport_freeze_edited_in_autocad_is_read_as_edited() {
    // Every layer thawed in AutoCAD (no 331 left) stays thawed; a layer it froze instead is read.
    let (_, p) = frozen_vp_dxf();
    let r = vp_record(&p, "2");
    let thawed: Vec<(String, String)> = p.iter().enumerate().filter(|(i, (c, _))| !(r.contains(i) && c == "331")).map(|(_, t)| t.clone()).collect();
    assert!(viewport_frozen(&read_dxf(join(&thawed).as_bytes()).unwrap(), 2).is_empty());
    let mut zero = p.clone();
    for t in &mut zero[r] {
        if t.0 == "331" {
            t.1 = layer_handle(&p, "0");
        }
    }
    assert_eq!(viewport_frozen(&read_dxf(join(&zero).as_bytes()).unwrap(), 2), ["0"]);
}

#[test]
fn viewport_frozen_layers_survive_dwg() {
    crate::dwg_worker::allow_in_process();
    let (d, _) = frozen_vp_dxf();
    let dwg = write(&d, "t.dwg").unwrap();
    let back = read(&dwg, "t.dwg").unwrap();
    assert_eq!(viewport_frozen(&back, 2), vec!["Walls".to_string(), "A B".to_string()]);
    // The DWG holds them in group 331, what AutoCAD reads.
    let p = pairs(&String::from_utf8(craft_dwg::dwg_to_dxf(&dwg).unwrap()).unwrap());
    assert_eq!(frozen_331(&p), [layer_handle(&p, "Walls"), layer_handle(&p, "A B")]);
}

#[test]
fn viewport_layer_colors_roundtrip() {
    let mut d = sample();
    let paper = Space::Paper("Layout1".into());
    let vp = |id: u32, frozen: Vec<String>, colors: Vec<(String, Color)>| {
        EntityKind::Viewport(Viewport {
            center: Vec3::new(5.0, 4.0, 0.0),
            width: 8.0,
            height: 6.0,
            view_center: Vec2::new(5.0, 2.5),
            view_height: 12.0,
            id,
            locked: false,
            frozen_layers: frozen,
            layer_colors: colors,
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        })
    };
    let colors = vec![("Walls".to_string(), Color::Index(5)), ("A B".to_string(), Color::True(cadcraft_color::Rgb(255, 128, 0)))];
    d.add(&paper, Common::default(), vp(2, Vec::new(), colors.clone())).unwrap();
    d.add(&paper, Common::default(), vp(3, Vec::new(), Vec::new())).unwrap();
    // Frozen layers and colour overrides share one CADCraft xdata group.
    d.add(&paper, Common::default(), vp(4, vec!["Walls".into()], colors.clone())).unwrap();
    let back = roundtrip(&d);
    let found: Vec<(u32, Vec<String>, Vec<(String, Color)>)> = back
        .layouts
        .iter()
        .flat_map(|l| l.entities.iter())
        .filter_map(|e| match &e.kind {
            EntityKind::Viewport(v) => Some((v.id, v.frozen_layers.clone(), v.layer_colors.clone())),
            _ => None,
        })
        .collect();
    assert!(found.contains(&(2, Vec::new(), colors.clone())), "{found:?}");
    assert!(found.contains(&(3, Vec::new(), Vec::new())), "{found:?}");
    assert!(found.contains(&(4, vec!["Walls".to_string()], colors)), "{found:?}");
}

fn full_dim_style() -> DimStyle {
    DimStyle {
        name: "Mech".into(),
        scale: 2.5,
        arrow_size: 0.25,
        ext_offset: 0.1,
        ext_extend: 0.2,
        text_height: 0.3,
        text_gap: 0.05,
        decimals: 3,
        angular_decimals: 2,
        linear_factor: 0.5,
        text_above: 1,
        text_inside_horizontal: false,
        text_outside_horizontal: false,
        arrow_block: "_ArchTick".into(),
        tick_size: 0.15,
        dim_line_color: Color::Index(1),
        ext_line_color: Color::ByLayer,
        text_color: Color::Index(5),
        text_style: "Romans".into(),
        post: "<> mm".into(),
        center_mark: -0.1,
        zero_suppression: 12,
        linear_unit: 4,
        tolerance: true,
        tol_plus: 0.02,
        tol_minus: 0.01,
        baseline_spacing: 0.5,
        annotative: true,
        arrow_block1: "_DOT".into(),
        arrow_block2: "_Open".into(),
        dim_line_extend: 0.125,
        text_just: 2,
        round: 0.25,
        decimal_separator: ",".into(),
        fraction_format: 1,
        limits: true,
        tol_decimals: 2,
        tol_scale: 0.75,
        tol_zero_suppression: 8,
        alt: true,
        alt_factor: 0.03937,
        alt_decimals: 3,
        alt_post: "[<>]".into(),
        alt_round: 0.005,
        alt_unit: 6,
        alt_zero_suppression: 4,
        alt_tol_zero_tight: 3,
        user_positioned_text: true,
        angular_unit: 1,
        suppress_ext1: true,
        suppress_ext2: true,
        ..DimStyle::default()
    }
}

#[test]
fn dimstyle_roundtrips_every_field() {
    let mut d = Drawing::new_imperial();
    d.text_styles.push(TextStyle { name: "Romans".into(), font: "romans.shx".into(), ..TextStyle::default() });
    d.dim_styles.push(full_dim_style());
    let text = write_dxf(&d);
    // Arrowheads are blocks referenced by handle (342/343/344) with DIMSAH set.
    assert!(text.contains("_ArchTick") && text.contains("_DOT") && text.contains("_Open"));
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.dim_style("Mech").unwrap(), &full_dim_style());
    assert_eq!(back.dim_style("Standard").unwrap(), &DimStyle::default());
    // Generated arrowhead blocks are not imported as user blocks, so they never pile up.
    assert!(back.blocks.keys().all(|k| !k.starts_with('_')), "{:?}", back.blocks.keys().collect::<Vec<_>>());
    let again = roundtrip(&back);
    assert_eq!(again.dim_styles, back.dim_styles);
    assert_eq!(write_dxf(&again).matches("AcDbBlockBegin").count(), write_dxf(&back).matches("AcDbBlockBegin").count());
}

#[test]
fn user_block_arrowheads_are_referenced_not_regenerated() {
    let mut d = Drawing::new_imperial();
    let mut b = Block::new("MyArrow");
    b.entities.push(Entity::new(Handle(0x60), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 0.5 })));
    d.blocks.insert("MyArrow".into(), std::sync::Arc::new(b));
    d.dim_styles.push(DimStyle { name: "U".into(), arrow_block: "MyArrow".into(), ..DimStyle::default() });
    let back = roundtrip(&d);
    assert_eq!(back.dim_style("U").unwrap().arrow_block, "MyArrow");
    assert!(back.block("MyArrow").is_some());
    assert_eq!(back.blocks.len(), d.blocks.len());
}

/// Every standard arrowhead CADCraft generates reads back as its own geometry, through DXF and
/// DWG, so reopening a drawing CADCraft wrote never turns them into user blocks.
#[test]
fn generated_arrowhead_blocks_are_not_kept_as_user_blocks() {
    let mut d = Drawing::new_metric();
    for (i, (_, name)) in crate::dxf_ext::ARROWS.iter().enumerate() {
        d.dim_styles.push(DimStyle { name: format!("S{i}"), arrow_block: (*name).into(), ..DimStyle::default() });
    }
    let dxf = write_dxf(&d);
    for (_, name) in crate::dxf_ext::ARROWS.iter().filter(|(k, _)| *k != cadcraft_render::Arrowhead::ClosedFilled) {
        assert!(dxf.contains(&format!("\r\n{name}\r\n")), "{name} is written");
    }
    let dwg = craft_dwg::dxf_to_dwg(dxf.as_bytes()).unwrap();
    let from_dwg = read_dxf(&craft_dwg::dwg_to_dxf(&dwg).unwrap()).unwrap();
    for (back, what) in [(read_dxf(dxf.as_bytes()).unwrap(), "DXF"), (from_dwg, "DWG")] {
        assert!(back.blocks.keys().all(|k| !k.starts_with('_')), "{what}: {:?}", back.blocks.keys().collect::<Vec<_>>());
        assert!(roundtrip(&back).blocks.keys().all(|k| !k.starts_with('_')), "{what}: second save");
    }
}

/// A file's own arrowhead block with a standard name (AutoCAD's `_Dot` is a closed polyline
/// with width, not CADCraft's disc of solids) is kept when only a dimension style names it, and
/// saved as it was, through DXF and DWG, instead of being replaced by CADCraft's geometry.
#[test]
fn file_arrowhead_blocks_with_standard_names_are_kept() {
    let mut d = Drawing::new_metric();
    let donut = LwPolyline {
        vertices: vec![
            PolyVertex { p: Vec2::new(-0.25, 0.0), bulge: 1.0, start_width: 0.5, end_width: 0.5 },
            PolyVertex { p: Vec2::new(0.25, 0.0), bulge: 1.0, start_width: 0.5, end_width: 0.5 },
        ],
        closed: true,
        const_width: 0.0,
        elevation: 0.0,
        plinegen: false,
    };
    for (name, kind) in [("_Dot", EntityKind::LwPolyline(donut)), ("_DotSmall", EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 0.0625 }))] {
        let mut b = Block::new(name);
        b.entities.push(Entity::new(Handle(0), kind));
        d.blocks.insert(name.into(), std::sync::Arc::new(b));
    }
    d.dim_styles.push(DimStyle { name: "Dots".into(), arrow_block1: "_Dot".into(), arrow_block2: "_DotSmall".into(), ..DimStyle::default() });
    let kinds = |d: &Drawing, name: &str| d.block(name).map(|b| b.entities.iter().map(|e| e.kind.clone()).collect::<Vec<_>>()).unwrap_or_default();
    let dxf = write_dxf(&d);
    let dwg = craft_dwg::dxf_to_dwg(dxf.as_bytes()).unwrap();
    let from_dwg = read_dxf(&craft_dwg::dwg_to_dxf(&dwg).unwrap()).unwrap();
    for (back, what) in [(read_dxf(dxf.as_bytes()).unwrap(), "DXF"), (from_dwg, "DWG")] {
        for name in ["_Dot", "_DotSmall"] {
            assert_eq!(kinds(&back, name), kinds(&d, name), "{what}: {name}");
        }
        let again = write_dxf(&back);
        assert!(!again.contains("\nSOLID\r"), "{what}: no arrowhead geometry of CADCraft's is written");
        assert_eq!(kinds(&roundtrip(&back), "_Dot"), kinds(&d, "_Dot"), "{what}: a second save keeps it too");
    }
}

#[test]
fn dimension_overrides_roundtrip_as_dstyle_xdata() {
    let mut d = Drawing::new_imperial();
    d.text_styles.push(TextStyle { name: "Romans".into(), font: "romans.shx".into(), ..TextStyle::default() });
    let mut dm = dim(DimKind::Linear { rotation: 0.0 }, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
    let raw = serde_json::json!({
        "arrowSize": 0.5,
        "dimLineColor": 3,
        "textStyle": "Romans",
        "arrowBlock1": "_Dot",
        "arrowBlock": "",
        "decimalSeparator": ",",
        "suppressExt1": true,
        "post": "<> mm",
        "decimals": 2,
        "textJust": 1,
        "altFactor": 25.4,
    });
    dm.overrides = raw.as_object().unwrap().clone();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm.clone())).unwrap();
    let text = write_dxf(&d);
    assert!(text.contains("DSTYLE"));
    let back = read_dxf(text.as_bytes()).unwrap();
    let got = first(&back, |k| if let EntityKind::Dimension(x) = k { Some(x.clone()) } else { None });
    // Values come back canonical (colours as colour objects); the effective style is identical.
    assert_eq!(got.overrides.len(), dm.overrides.len(), "{:?}", got.overrides);
    let base = DimStyle::default();
    assert_eq!(base.with_overrides(&got.overrides), base.with_overrides(&dm.overrides));
    assert_eq!(got.overrides.get("dimLineColor"), Some(&serde_json::to_value(Color::Index(3)).unwrap()));
    // Canonical values round-trip exactly.
    let again = first(&roundtrip(&back), |k| if let EntityKind::Dimension(x) = k { Some(x.clone()) } else { None });
    assert_eq!(again.overrides, got.overrides);
}

#[test]
fn dimension_text_inside_before_roundtrips_as_cadcraft_xdata() {
    use serde_json::json;

    let roundtrip_with = |overrides: serde_json::Value| {
        let mut d = Drawing::new_imperial();
        let mut dm = dim(DimKind::Linear { rotation: 0.0 }, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        dm.overrides = overrides.as_object().unwrap().clone();
        d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
        let text = write_dxf(&d);
        let back = read_dxf(text.as_bytes()).unwrap();
        let got = first(&back, |k| if let EntityKind::Dimension(x) = k { Some(x.clone()) } else { None });
        (text, back, got)
    };

    for (raw, want) in [
        (json!({ "textJust": 1, "textInside": true, Dimension::TEXT_INSIDE_BEFORE: null }), json!(null)),
        (json!({ "textJust": 1, "textInside": true, Dimension::TEXT_INSIDE_BEFORE: false }), json!(false)),
        (json!({ "textJust": 1, "textInside": true, Dimension::TEXT_INSIDE_BEFORE: true }), json!(true)),
        (json!({ "textJust": 1, "textInside": true, Dimension::TEXT_INSIDE_BEFORE: 0 }), json!(false)),
    ] {
        let (text, back, got) = roundtrip_with(raw);
        assert!(text.contains("TIXBEFORE"), "saved under CADCRAFT xdata");
        assert!(!text.contains(Dimension::TEXT_INSIDE_BEFORE), "must not be written as a DXF dimension variable");
        assert_eq!(got.overrides.get("textInside"), Some(&json!(true)));
        assert_eq!(got.overrides.get(Dimension::TEXT_INSIDE_BEFORE), Some(&want));
        let again = first(&roundtrip(&back), |k| if let EntityKind::Dimension(x) = k { Some(x.clone()) } else { None });
        assert_eq!(again.overrides, got.overrides);
    }

    // Stale saved state when textInside is false or absent is neither written nor restored.
    for raw in [
        json!({ "textJust": 1, "textInside": false, Dimension::TEXT_INSIDE_BEFORE: false }),
        json!({ "textJust": 1, Dimension::TEXT_INSIDE_BEFORE: false }),
    ] {
        let (text, _, got) = roundtrip_with(raw);
        assert!(!text.contains("TIXBEFORE"), "{text}");
        assert!(!got.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{:?}", got.overrides);
    }

    // Damaged TIXBEFORE xdata is ignored on read.
    let (text, _, _) = roundtrip_with(json!({ "textJust": 1, "textInside": true, Dimension::TEXT_INSIDE_BEFORE: false }));
    for bad in [
        text.replacen("1000\r\nfalse\r\n", "1000\r\nbogus\r\n", 1),
        text.replacen("1000\r\nfalse\r\n", "1070\r\n0\r\n", 1),
        text.replacen("1000\r\nTIXBEFORE\r\n1002\r\n{\r\n1000\r\nfalse\r\n1002\r\n}\r\n", "1000\r\nTIXBEFORE\r\n1002\r\n{\r\n1000\r\nnone\r\n", 1),
    ] {
        assert_ne!(bad, text);
        let back = read_dxf(bad.as_bytes()).unwrap();
        let got = first(&back, |k| if let EntityKind::Dimension(x) = k { Some(x.clone()) } else { None });
        assert_eq!(got.overrides.get("textInside"), Some(&json!(true)));
        assert!(!got.overrides.contains_key(Dimension::TEXT_INSIDE_BEFORE), "{:?}", got.overrides);
    }
}

/// A drawing with `n` lines, circles and polylines on a grid (issue #57's tests).
fn many_entities(n: usize) -> Drawing {
    let mut d = Drawing::new_imperial();
    for i in 0..n {
        let (x, y) = ((i % 300) as f64 * 10.0, (i / 300) as f64 * 10.0);
        let kind = match i % 3 {
            0 => EntityKind::Line(Line { a: Vec3::new(x, y, 0.0), b: Vec3::new(x + 4.0, y + (i % 7) as f64, 0.0) }),
            1 => EntityKind::Circle(Circle { center: Vec3::new(x, y, 0.0), radius: 1.0 + (i % 5) as f64 }),
            _ => EntityKind::LwPolyline(LwPolyline {
                vertices: (0..8).map(|k| PolyVertex::new(Vec2::new(x + f64::from(k), y + (k % 3) as f64))).collect(),
                closed: false,
                const_width: 0.0,
                elevation: 0.0,
                plinegen: false,
            }),
        };
        d.add(&Space::Model, Common::default(), kind).unwrap();
    }
    d
}

/// An AutoCAD 2010 (AC1024) DWG of `n` entities, made through the DWG bridge.
#[cfg(not(target_arch = "wasm32"))]
fn ac1024_dwg(n: usize) -> Vec<u8> {
    let dxf = write_dxf(&many_entities(n)).replacen("AC1015", "AC1024", 1);
    let dwg = craft_dwg::dxf_to_dwg(dxf.as_bytes()).unwrap();
    assert_eq!(craft_dwg::version(&dwg).as_deref(), Some("AC1024"));
    dwg
}

/// Issue #57: an AutoCAD 2010 DWG with tens of thousands of entities opens completely, and its
/// DXF rendition stays far inside the limits (about 6 bytes of DXF and 0.4 group codes per DWG
/// byte), so a 10 MB file is nowhere near them.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn ac1024_dwg_with_many_entities_opens() {
    crate::dwg_worker::allow_in_process();
    let n = 30_000;
    let dwg = ac1024_dwg(n);
    let dxf = craft_dwg::dwg_to_dxf(&dwg).unwrap();
    let tags = craft_dxf::parse(&dxf).unwrap().len();
    assert!(dxf.len() < dwg.len() * 20, "DXF {} bytes from {} DWG bytes", dxf.len(), dwg.len());
    assert!(tags < dwg.len(), "{tags} group codes from {} DWG bytes", dwg.len());
    let d = read(&dwg, "big.dwg").unwrap();
    assert_eq!(d.entity_count(), n);
}

/// Issue #57: oversized input is rejected early, with a message naming the limit, never a panic.
/// A conversion that runs away (a damaged or misread DWG can make the reader produce a drawing
/// thousands of times larger than the file) stops at the DXF size limit instead of filling memory
/// and failing later with "file too large"; the DWG size is checked before reading; the DXF
/// group-code count before parsing.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn oversized_dwg_and_dxf_are_rejected_early() {
    let dwg = ac1024_dwg(3000);
    let full = craft_dwg::dwg_to_dxf(&dwg).unwrap().len();
    assert!(full > 400_000, "{full}");
    let limits = craft_dwg::Limits { max_dxf_bytes: 300_000, ..craft_dwg::Limits::DEFAULT };
    let e = craft_dwg::dwg_to_dxf_with(&dwg, limits).unwrap_err();
    assert!(e.starts_with("DWG: converting this 0."), "{e}");
    assert!(e.contains("MB file produced more than 0.3 MB of drawing data (the limit)"), "{e}");

    let limits = craft_dwg::Limits { max_dwg_bytes: 100_000, ..craft_dwg::Limits::DEFAULT };
    let e = craft_dwg::dwg_to_dxf_with(&dwg, limits).unwrap_err();
    assert!(e.starts_with("DWG: the file is 0.") && e.ends_with("MB, larger than the 0.1 MB accepted by this bridge"), "{e}");

    // Lines that aren't even group codes: the size is reported before anything is parsed.
    let text = "not a group code\nx\n".repeat(60);
    let e = craft_dxf::parse_with_limit(text.as_bytes(), 50).unwrap_err();
    assert_eq!(e.to_string(), "drawing too large: 60 DXF group codes, more than the 50 CADCraft reads (set CADCRAFT_MAX_DXF_TAGS to read more)");
}

#[test]
fn shared_dwg_diagnostics_keep_cadcraft_vocabulary() {
    assert_eq!(
        cadcraft_dwg_message("DWG: the file is 0.1 MB, larger than the 0.1 MB accepted by this bridge"),
        "DWG: the file is 0.1 MB, larger than the 0.1 MB CADCraft opens"
    );
    assert_eq!(
        cadcraft_dwg_message("DWG: 2 objects of types this bridge can't preserve were left out (FOO × 2)"),
        "DWG: 2 objects of types CADCraft doesn't keep were left out (FOO × 2)"
    );
    assert_eq!(
        cadcraft_dwg_message("DWG version `AC1015` can't be written (this bridge writes AC1018+)"),
        "DWG version `AC1015` can't be written (CADCraft writes AC1018+)"
    );
    assert_eq!(
        cadcraft_dwg_message("DXF: the input is 1024 MB, larger than the 1024 MB accepted for DWG conversion"),
        "DXF: the input is 1024 MB, larger than the 1024 MB CADCraft converts to DWG"
    );
}

/// An attribute's vertical alignment is group 74; its group 73 is the field length. acadrust's
/// DWG bridge writes the field length (0) for every ATTRIB and ATTDEF, and the reader took it
/// for the alignment, so a middle-centred attribute from any DWG was drawn with its baseline on
/// the alignment point, half a height too high (a top-aligned one a whole height, a
/// bottom-aligned one a third below); left-aligned ones were saved by their precomputed
/// insertion point.
#[test]
fn attribute_vertical_alignment_is_group_74_not_the_field_length() {
    let dxf = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nINSERT\n66\n1\n2\nB\n10\n0\n20\n0\n\
0\nATTRIB\n8\n0\n10\n0\n20\n0\n40\n2\n1\nX\n11\n5\n21\n7\n2\nT\n70\n0\n73\n0\n72\n1\n74\n3\n\
0\nSEQEND\n\
0\nATTDEF\n8\n0\n10\n0\n20\n0\n40\n2\n1\nX\n3\nP\n11\n5\n21\n7\n2\nT\n70\n0\n73\n0\n72\n2\n74\n2\n\
0\nTEXT\n8\n0\n10\n0\n20\n0\n40\n2\n1\nX\n11\n5\n21\n7\n72\n1\n73\n2\n\
0\nENDSEC\n0\nEOF\n";
    let d = read(dxf.as_bytes(), "x.dxf").unwrap();
    let ins = d.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None }).unwrap();
    let a = &ins.attribs[0].text;
    assert_eq!(
        (a.halign, a.valign, a.align_pt),
        (HAlign::Center, VAlign::Top, Some(Vec3::new(5.0, 7.0, 0.0))),
        "placed attribute: 74 = 3 is top, 73 = 0 is the field length"
    );
    let def = d.model.iter().find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(&a.text) } else { None }).unwrap();
    assert_eq!(
        (def.halign, def.valign, def.align_pt),
        (HAlign::Right, VAlign::Middle, Some(Vec3::new(5.0, 7.0, 0.0))),
        "definition: 74 = 2 is middle"
    );
    let t = d.model.iter().find_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t) } else { None }).unwrap();
    assert_eq!((t.halign, t.valign), (HAlign::Center, VAlign::Middle), "TEXT keeps group 73");
}

/// The writer's side of the above: an attribute definition and an attribute in each of the 15
/// justifications come back with the same one from a DXF CADCraft saved (it writes the
/// alignment as group 74 and no field length) and from a DWG saved from that DXF, whose
/// DWG→DXF rendition writes the field length `73 0` before `74`.
#[test]
fn attributes_keep_all_fifteen_justifications_through_dxf_and_dwg() {
    use HAlign as H;
    use VAlign as V;
    let justifications = [
        (H::Left, V::Baseline),
        (H::Center, V::Baseline),
        (H::Right, V::Baseline),
        (H::Aligned, V::Baseline),
        (H::Middle, V::Baseline),
        (H::Fit, V::Baseline),
        (H::Left, V::Top),
        (H::Center, V::Top),
        (H::Right, V::Top),
        (H::Left, V::Middle),
        (H::Center, V::Middle),
        (H::Right, V::Middle),
        (H::Left, V::Bottom),
        (H::Center, V::Bottom),
        (H::Right, V::Bottom),
    ];
    let text = |i: usize, (halign, valign): (HAlign, VAlign)| Text {
        insert: Vec3::new(0.0, 10.0 * i as f64, 0.0),
        align_pt: ((halign, valign) != (H::Left, V::Baseline)).then(|| Vec3::new(20.0, 10.0 * i as f64, 0.0)),
        height: 2.5,
        value: format!("V{i}"),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign,
        valign,
        backwards: false,
        upside_down: false,
    };
    let attrib = |i: usize, j: (HAlign, VAlign)| Attrib {
        tag: format!("T{i}"),
        text: text(i, j),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let mut d = Drawing::new_metric();
    let mut b = Block::new("J");
    for (i, &j) in justifications.iter().enumerate() {
        b.entities.push(Entity::new(Handle(0x50 + i as u64), EntityKind::AttDef(attrib(i, j))));
    }
    d.blocks.insert("J".into(), std::sync::Arc::new(b));
    let insert = Insert {
        block: "J".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: justifications.iter().enumerate().map(|(i, &j)| attrib(i, j)).collect(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
    let dxf = write_dxf(&d);
    // The DWG half needs the DWG bridge, which wasm32 and FreeBSD aarch64 build without
    // (craft-dwg's build script); the DXF half runs everywhere.
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    let from_dwg = Some(read_dxf(&craft_dwg::dwg_to_dxf(&craft_dwg::dxf_to_dwg(dxf.as_bytes()).unwrap()).unwrap()).unwrap());
    #[cfg(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))]
    let from_dwg = None;
    for (back, what) in [Some((read_dxf(dxf.as_bytes()).unwrap(), "DXF")), from_dwg.map(|d| (d, "DWG"))].into_iter().flatten() {
        let ins = first(&back, |k| if let EntityKind::Insert(i) = k { Some(i.clone()) } else { None });
        let defs: Vec<Attrib> = back
            .block("J")
            .unwrap()
            .entities
            .iter()
            .filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.clone()) } else { None })
            .collect();
        for (i, &j) in justifications.iter().enumerate() {
            let tag = format!("T{i}");
            let att = ins.attribs.iter().find(|a| a.tag == tag).unwrap_or_else(|| panic!("{what}: attribute {tag}"));
            assert_eq!((att.text.halign, att.text.valign), j, "{what}: attribute {tag}");
            let def = defs.iter().find(|a| a.tag == tag).unwrap_or_else(|| panic!("{what}: definition {tag}"));
            assert_eq!((def.text.halign, def.text.valign), j, "{what}: definition {tag}");
        }
    }
}

/// Issue #800: one unreadable object record doesn't fail the whole DWG. The reader skips it, the
/// rest opens, and the drawing's read notes say how many records were left out and of which
/// types, so a partial read never passes for a complete one. A complete read has no notes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn damaged_dwg_opens_partially_and_says_what_it_left_out() {
    crate::dwg_worker::allow_in_process();
    let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
    for i in 0..200 {
        dxf += &format!("0\nLINE\n8\n0\n10\n{i}\n20\n0\n11\n{i}\n21\n10\n");
    }
    dxf += "0\nENDSEC\n0\nEOF\n";
    let d = read(dxf.as_bytes(), "lines.dxf").unwrap();
    let dwg = crate::write_with(&d, "lines.dwg", &crate::SaveOptions { version: Some(crate::Version::R2000), binary: false }).unwrap();
    let whole = read(&dwg, "lines.dwg").unwrap();
    assert_eq!((whole.entity_count(), whole.read_notes.len()), (200, 0));

    // Damage a few bytes at a time across the objects area: every damaged copy that still reads
    // as a DWG either reads whole or notes what it left out.
    let mut partial = 0;
    for at in (dwg.len() / 4..dwg.len() * 3 / 5).step_by(97) {
        let mut b = dwg.clone();
        b[at..at + 6].iter_mut().for_each(|x| *x ^= 0xA5);
        let Ok(d) = read(&b, "damaged.dwg") else { continue };
        if d.entity_count() < 200 {
            assert_eq!(d.read_notes.len(), 1, "{} lines read, no note", d.entity_count());
        }
        if let [note] = d.read_notes.as_slice() {
            assert!(note.starts_with("DWG: ") && note.contains(" couldn't be read and "), "{note}");
            assert!(note.ends_with("saving over the original file would lose it") || note.ends_with("would lose them"), "{note}");
            partial += 1;
        }
    }
    assert!(partial > 0, "no damaged copy read partially");
}

/// #4313: an R11/R12 DWG (AC1009) opens. `craft_dwg::is_dwg` accepts the magic and acadrust
/// 0.6.9's legacy dispatch (`AC1009`/`AD1009`) reads the file with no version gate, so the
/// parity table's "read: no" for R12 ("acadrust doesn't target pre-R13") was stale: acadrust
/// has shipped AC1009 DWG read since 0.6.2, with comprehensive support since 0.6.6.
/// CADCraft cannot *write* R12 DWG (`craft_dwg::encode` starts at AC1012), so the fixture
/// comes from acadrust itself, at the version it names.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn r12_ac1009_dwg_reads() {
    use acadrust::{CadDocument, DwgWriter, DxfVersion, EntityType, Line};
    crate::dwg_worker::allow_in_process();
    let mut doc = CadDocument::with_version(DxfVersion::AC1009);
    let lines = [(0.0, 0.0, 100.0, 50.0), (10.0, 20.0, 30.0, 40.0), (-5.0, 1.0, 0.0, 2.5)];
    for &(x1, y1, x2, y2) in &lines {
        doc.add_entity(EntityType::Line(Line::from_coords(x1, y1, 0.0, x2, y2, 0.0))).unwrap();
    }
    let dwg = DwgWriter::write_to_vec(&doc).unwrap();
    assert_eq!(craft_dwg::version(&dwg).as_deref(), Some("AC1009"));
    let back = read(&dwg, "x.dwg").unwrap();
    assert_eq!(back.entity_count(), lines.len(), "every line opens");
    assert!(back.read_notes.is_empty(), "a whole read leaves no notes: {:?}", back.read_notes);
    let got: Vec<((f64, f64), (f64, f64))> = back
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(((l.a.x, l.a.y), (l.b.x, l.b.y))),
            _ => None,
        })
        .collect();
    for &(x1, y1, x2, y2) in &lines {
        assert!(got.contains(&((x1, y1), (x2, y2))), "line ({x1}, {y1})-({x2}, {y2}) lost; got {got:?}");
    }
}

/// A dimension's standard DIMASSOC objects carry the same associations as CADCraft's xdata, so
/// a file from another writer (xdata stripped) still follows its geometry: a linear dimension's
/// two origins, a polyline's vertex named by its segment (#1049), and since #1651 a radial
/// dimension's circle, whose centre comes back as a `Center` link and its rim point as
/// `OnCircle`.
#[test]
fn dimension_associativity_roundtrips() {
    let mut d = Drawing::new_imperial();
    let c = Common::default;
    let l1 = d.add(&Space::Model, c(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(0.0, 5.0, 0.0) })).unwrap();
    let l2 = d.add(&Space::Model, c(), EntityKind::Line(Line { a: Vec3::new(10.0, 0.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) })).unwrap();
    let ci = d.add(&Space::Model, c(), EntityKind::Circle(Circle { center: Vec3::new(20.0, 0.0, 0.0), radius: 2.0 })).unwrap();
    let pl = d
        .add(
            &Space::Model,
            c(),
            EntityKind::LwPolyline(LwPolyline {
                vertices: vec![PolyVertex::new(Vec2::new(30.0, 0.0)), PolyVertex::new(Vec2::new(32.0, 0.0)), PolyVertex::new(Vec2::new(32.0, 3.0))],
                closed: false,
                const_width: 0.0,
                elevation: 0.0,
                plinegen: false,
            }),
        )
        .unwrap();
    let mut lin = dim(DimKind::Linear { rotation: 0.0 }, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
    lin.assoc = vec![
        DimAssoc { point: "p13".into(), handle: l1, snap: AssocSnap::Start },
        DimAssoc { point: "p14".into(), handle: l2, snap: AssocSnap::Start },
    ];
    let mut ali = dim(DimKind::Aligned, Vec3::new(22.0, 0.0, 0.0), Vec3::new(32.0, 3.0, 0.0));
    ali.assoc = vec![
        DimAssoc { point: "p13".into(), handle: ci, snap: AssocSnap::OnCircle { angle: 0.0 } },
        DimAssoc { point: "p14".into(), handle: pl, snap: AssocSnap::Vertex { index: 2 } },
        DimAssoc { point: "defpt".into(), handle: l1, snap: AssocSnap::Intersection { other: l2 } },
    ];
    let mut rad = dim(DimKind::Radius, Vec3::new(20.0, 0.0, 0.0), Vec3::ZERO);
    rad.assoc = vec![DimAssoc { point: "defpt".into(), handle: ci, snap: AssocSnap::Center }];
    let hl = d.add(&Space::Model, c(), EntityKind::Dimension(lin.clone())).unwrap();
    let ha = d.add(&Space::Model, c(), EntityKind::Dimension(ali.clone())).unwrap();
    let hr = d.add(&Space::Model, c(), EntityKind::Dimension(rad.clone())).unwrap();
    let text = write_dxf(&d);
    assert!(text.contains("DIMASSOC") && text.contains("ACAD_DIMASSOC") && text.contains("AcDbOsnapPointRef"));
    let back = read_dxf(text.as_bytes()).unwrap();
    let assoc_of = |d: &Drawing, h: Handle| match &d.entity(h).unwrap().kind {
        EntityKind::Dimension(x) => x.assoc.clone(),
        _ => panic!(),
    };
    assert_eq!(assoc_of(&back, hl), lin.assoc);
    assert_eq!(assoc_of(&back, ha), ali.assoc);
    assert_eq!(assoc_of(&back, hr), rad.assoc);
    // Entities owning reactors still land in model space.
    assert_eq!(back.model.len(), d.model.len());
    assert!(back.layouts.iter().all(|l| l.entities.is_empty()));

    // Without CADCraft's xdata (a file from another writer), the standard DIMASSOC objects
    // still give the extension-line links.
    let tags = craft_dxf::parse(text.as_bytes()).unwrap();
    let mut stripped = Vec::new();
    let mut skipping = false;
    for t in tags {
        if t.code == 1001 {
            skipping = t.str() == "CADCRAFT";
        } else if t.code < 1000 {
            skipping = false;
        }
        if !skipping {
            stripped.push(t);
        }
    }
    let foreign = read_dxf(craft_dxf::write_ascii(&stripped).as_bytes()).unwrap();
    assert_eq!(assoc_of(&foreign, hl), lin.assoc);
    let fa = assoc_of(&foreign, ha);
    assert_eq!(fa.len(), 2);
    assert_eq!(fa[1], ali.assoc[1], "the polyline vertex, named by its segment (#1049)");
    assert!(matches!(fa[0].snap, AssocSnap::OnCircle { angle } if angle.abs() < 1e-9));
    let fr = assoc_of(&foreign, hr);
    assert_eq!(fr.len(), 2, "a radial dimension's circle comes from the standard DIMASSOC");
    assert_eq!(fr[0], rad.assoc[0], "the centre");
    assert!(matches!(fr[1].snap, AssocSnap::OnCircle { angle } if angle.is_finite()));
}

/// #1049: a polyline vertex is referenced as AutoCAD does: an end of one of its segments,
/// numbered from 1 (subentity type 73 = 2, segment in 91, osnap 1 end / 13 start, parameter 1 /
/// 0), preferring a straight segment. The cases are the ones observed in AutoCAD 2026 (black box)
/// in the PR review.
#[test]
fn polyline_vertex_references_name_the_segment() {
    let poly = |pts: &[(f64, f64)], closed: bool, bulges: &[(usize, f64)]| LwPolyline {
        vertices: pts
            .iter()
            .enumerate()
            .map(|(i, (x, y))| {
                let b = bulges.iter().find(|(j, _)| *j == i).map_or(0.0, |(_, b)| *b);
                PolyVertex::with_bulge(Vec2::new(*x, *y), b)
            })
            .collect(),
        closed,
        const_width: 0.0,
        elevation: 0.0,
        plinegen: false,
    };
    let refs = |p: &LwPolyline| (0..p.vertices.len()).map(|i| crate::dxf_write::polyline_vertex_ref(p, i)).collect::<Vec<_>>();
    // Open: vertex 0 is the start of segment 1, vertex k the end of segment k.
    let open = poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (40.0, 60.0)], false, &[]);
    assert_eq!(refs(&open), [Some((13, 0.0, 1)), Some((1, 1.0, 1)), Some((1, 1.0, 2)), Some((1, 1.0, 3))]);
    // Closed (clockwise): the same; the closing segment is the 4th.
    let closed = poly(&[(0.0, 0.0), (0.0, 60.0), (100.0, 60.0), (100.0, 0.0)], true, &[]);
    assert_eq!(refs(&closed), [Some((13, 0.0, 1)), Some((1, 1.0, 1)), Some((1, 1.0, 2)), Some((1, 1.0, 3))]);
    // An arc as segment 3: its end, vertex 3, is the start of the straight segment 4 instead.
    let arc = poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (40.0, 60.0), (0.0, 30.0)], true, &[(2, 0.5)]);
    assert_eq!(refs(&arc)[3], Some((13, 0.0, 4)));
    assert_eq!(refs(&arc)[2], Some((1, 1.0, 2)));
    // Between two arcs there is no straight segment: no reference.
    let arcs = poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0)], false, &[(0, 0.5), (1, 0.5)]);
    assert_eq!(refs(&arcs)[1], None);
}

/// #1049: dimensions on the vertices of a polyline are written with segment references, and a
/// file with only those (another writer's, whose reference points AutoCAD leaves at 0,0) is read
/// back to the same vertices.
#[test]
fn polyline_vertex_dimensions_round_trip_by_segment() {
    let mut d = Drawing::new_metric();
    let c = Common::default;
    let pts = [(0.0, 0.0), (160.0, 0.0), (160.0, 210.0), (0.0, 210.0)];
    let pl = d
        .add(
            &Space::Model,
            c(),
            EntityKind::LwPolyline(LwPolyline {
                vertices: pts.iter().map(|(x, y)| PolyVertex::new(Vec2::new(*x, *y))).collect(),
                closed: true,
                const_width: 0.0,
                elevation: 0.0,
                plinegen: false,
            }),
        )
        .unwrap();
    let mut on_pl = dim(DimKind::Linear { rotation: std::f64::consts::FRAC_PI_2 }, Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 210.0, 0.0));
    on_pl.assoc = vec![
        DimAssoc { point: "p13".into(), handle: pl, snap: AssocSnap::Vertex { index: 0 } },
        DimAssoc { point: "p14".into(), handle: pl, snap: AssocSnap::Vertex { index: 3 } },
    ];
    let hp = d.add(&Space::Model, c(), EntityKind::Dimension(on_pl.clone())).unwrap();
    let text = write_dxf(&d);
    let tags = craft_dxf::parse(text.as_bytes()).unwrap();
    // Each reference to the polyline: (72, 73, 91).
    let refs: Vec<(i64, i64, i64)> = tags
        .iter()
        .enumerate()
        .filter(|(_, t)| t.code == 331 && t.str() == pl.hex())
        .map(|(i, _)| {
            let back = |code: i32| tags[..i].iter().rev().find(|t| t.code == code).and_then(|t| t.str().parse().ok()).unwrap_or(-1);
            let fwd = |code: i32| tags[i..].iter().find(|t| t.code == code).and_then(|t| t.str().parse().ok()).unwrap_or(-1);
            (back(72), fwd(73), fwd(91))
        })
        .collect();
    assert_eq!(refs, [(13, 2, 1), (1, 2, 3)]);

    // Without CADCraft's xdata and with the reference points at 0,0 (as AutoCAD writes them),
    // the segments still give the vertices.
    let mut stripped = Vec::new();
    let mut skipping = false;
    let mut in_ref = false;
    for mut t in tags {
        if t.code == 1001 {
            skipping = t.str() == "CADCRAFT";
        } else if t.code < 1000 {
            skipping = false;
        }
        if t.code == 1 {
            in_ref = t.str() == "AcDbOsnapPointRef";
        }
        if in_ref && matches!(t.code, 10 | 20) {
            t = craft_dxf::Tag::new(t.code, craft_dxf::Value::Real(0.0));
        }
        if !skipping {
            stripped.push(t);
        }
    }
    let foreign = read_dxf(craft_dxf::write_ascii(&stripped).as_bytes()).unwrap();
    match &foreign.entity(hp).unwrap().kind {
        EntityKind::Dimension(x) => assert_eq!(x.assoc, on_pl.assoc),
        _ => panic!(),
    }
}

fn parametric_sample(d: &mut Drawing) -> (Vec<Constraint>, Parametric) {
    let l1 = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(4.0, 0.0, 0.0) })).unwrap();
    let l2 = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(4.0, 0.0, 0.0), b: Vec3::new(4.0, 3.0, 0.0) })).unwrap();
    let constraints = vec![
        Constraint { id: 1, kind: ConstraintKind::Horizontal, refs: vec![GeomRef::whole(l1)], name: String::new(), expr: String::new() },
        Constraint {
            id: 2,
            kind: ConstraintKind::Coincident,
            refs: vec![GeomRef::new(l1, Sub::End), GeomRef::new(l2, Sub::Start)],
            name: String::new(),
            expr: String::new(),
        },
        Constraint {
            id: 3,
            kind: ConstraintKind::Distance(DistAxis::Vertical),
            refs: vec![GeomRef::new(l2, Sub::Start), GeomRef::new(l2, Sub::End)],
            name: "d1".into(),
            expr: "width/2 + 1".into(),
        },
        Constraint {
            id: 4,
            kind: ConstraintKind::Angular,
            refs: vec![GeomRef::whole(l1), GeomRef::whole(l2)],
            name: "ang1".into(),
            expr: "90".into(),
        },
        Constraint {
            id: 5,
            kind: ConstraintKind::Fix,
            refs: vec![GeomRef::new(l2, Sub::Vertex(7)), GeomRef::new(l2, Sub::Segment(3))],
            name: String::new(),
            expr: String::new(),
        },
    ];
    // Long text (chunk boundaries inside strings, spaces at the edges), backslashes that
    // would look like DXF `\U+` escapes, and non-ASCII text.
    let long = format!("  {}  \\U+0041 \\\\ \"quoted\" Ünïcødé ✓ {}  ", "word ".repeat(80), "x".repeat(300));
    let parametric = Parametric {
        parameters: vec![
            Parameter { name: "width".into(), expr: "12.5".into(), description: long },
            Parameter { name: "h".into(), expr: "width*0.4".into(), description: String::new() },
        ],
        settings: ParametricSettings {
            infer: true,
            distance_tolerance: 0.125,
            angle_tolerance: 2.5,
            auto_types: vec!["Parallel".into(), "Tangent".into()],
            bars_visible: false,
            bar_exceptions: vec![l1],
            dims_visible: false,
            dim_exceptions: vec![l2],
            bar_transparency: 30,
        },
    };
    d.constraints = constraints.clone();
    d.parametric = parametric.clone();
    (constraints, parametric)
}

#[test]
fn constraints_and_parameters_roundtrip_exactly() {
    let mut d = Drawing::new_imperial();
    let (constraints, parametric) = parametric_sample(&mut d);
    let text = write_dxf(&d);
    assert!(text.contains("CADCRAFT_CONSTRAINTS") && text.contains("XRECORD"));
    assert!(!text.contains("\\U+0041"), "no DXF unicode escape may appear in the payload");
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.constraints, constraints);
    assert_eq!(back.parametric, parametric);
    let again = roundtrip(&back);
    assert_eq!(again.constraints, constraints);
    assert_eq!(again.parametric, parametric);
    // Drawings without parametric data carry no record.
    assert!(!write_dxf(&Drawing::new_imperial()).contains("CADCRAFT_CONSTRAINTS"));
}

#[test]
fn layer_states_roundtrip_next_to_constraints() {
    crate::dwg_worker::allow_in_process();
    let mut d = Drawing::new_imperial();
    let (constraints, _) = parametric_sample(&mut d);
    d.layers.push(Layer {
        name: "Wände".into(),
        color: Color::True(cadcraft_color::Rgb(200, 10, 40)),
        transparency: 30,
        description: "walls \\ hidden".into(),
        ..Layer::default()
    });
    d.layer_states.push(LayerState::new("Plot", d.layers.clone(), "Wände"));
    let mut off = d.layers.clone();
    for l in &mut off {
        (l.on, l.frozen, l.locked, l.plot) = (false, true, true, false);
    }
    d.layer_states.push(LayerState::new("All off", off, ""));
    let text = write_dxf(&d);
    // AutoCAD's dictionary holds both states; CADCraft's record isn't needed.
    assert!(text.contains("ACAD_LAYERSTATES") && !text.contains("CADCRAFT_LAYERSTATES"));
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.layer_states, d.layer_states);
    assert_eq!(back.constraints, constraints);
    assert_eq!(roundtrip(&back).layer_states, d.layer_states);
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(read(&write(&d, "x.dwg").unwrap(), "x.dwg").unwrap().layer_states, d.layer_states);
    // Drawings without saved layer states carry neither.
    let none = write_dxf(&Drawing::new_imperial());
    assert!(!none.contains("CADCRAFT_LAYERSTATES") && !none.contains("ACAD_LAYERSTATES"));
}

fn table_sample() -> Table {
    let cell = |t: &str| TableCell { text: t.into(), ..Default::default() };
    let mut rows = vec![
        vec![cell("Door schedule"), cell(""), cell("")],
        vec![cell("Mark"), cell("Size"), cell("Notes")],
        vec![cell("D1"), cell("900 x 2100"), cell(&"long note ".repeat(40))],
        vec![cell("D2"), cell("800 x 2100"), cell("")],
    ];
    rows[0][0].merged = Some((1, 3));
    rows[2][0].merged = Some((2, 1));
    Table {
        insert: Vec3::new(5.0, 20.0, 0.0),
        col_widths: vec![1.5, 2.5, 4.0],
        row_heights: vec![0.5, 0.4, 0.4, 0.4],
        cells: rows,
        style: "Schedule".into(),
        text_height: 0.2,
        title: true,
        header: true,
        ..Table::default()
    }
}

#[test]
fn tables_roundtrip_with_title_header_and_merges() {
    let mut d = Drawing::new_imperial();
    d.table_styles.push(TableStyle { name: "Schedule".into(), text_height: 0.25, margin: 0.1, title: false, header: true, ..TableStyle::default() });
    let t = table_sample();
    d.add(&Space::Model, Common::default(), EntityKind::Table(t.clone())).unwrap();
    let text = write_dxf(&d);
    assert!(text.contains("ACAD_TABLE") && text.contains("TABLESTYLE") && text.contains("*T1"));
    let back = read_dxf(text.as_bytes()).unwrap();
    let got = first(&back, |k| if let EntityKind::Table(x) = k { Some(x.clone()) } else { None });
    assert_eq!(got, t);
    assert_eq!(back.table_styles, d.table_styles);
    assert!(back.block("*T1").is_none(), "table blocks are regenerated, not imported");
    let again = roundtrip(&back);
    assert_eq!(first(&again, |k| if let EntityKind::Table(x) = k { Some(x.clone()) } else { None }), t);
    assert_eq!(again.blocks.len(), back.blocks.len());
}

#[test]
fn table_block_is_relative_to_the_insertion_point() {
    let d = Drawing::new_imperial();
    let t = table_sample();
    let ents = crate::dxf_write::table_block_entities(&d, &t, "0");
    let mut xs = Vec::new();
    for e in &ents {
        if let EntityKind::Line(l) = &e.kind {
            xs.extend([l.a.x, l.b.x]);
        }
    }
    assert!(!xs.is_empty());
    let (min, max) = xs.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    // Columns total 8 wide; the block starts at its own origin, not at the insert x of 5.
    assert!(min.abs() < 1e-9 && (max - 8.0).abs() < 1e-9, "block x range {min}..{max}");
}

#[test]
fn text_style_flags_roundtrip() {
    let mut d = Drawing::new_imperial();
    let st = TextStyle {
        name: "Mirror".into(),
        font: "romans.shx".into(),
        big_font: "bigfont.shx".into(),
        height: 0.0,
        last_height: 3.7,
        width_factor: 0.8,
        oblique: 15f64.to_radians(),
        backwards: true,
        upside_down: true,
        vertical: true,
        annotative: true,
    };
    d.text_styles.push(st.clone());
    d.text_styles.push(TextStyle { name: "Plain".into(), font: "arial.ttf".into(), backwards: true, ..TextStyle::default() });
    let back = roundtrip(&d);
    let got = back.text_style("Mirror").unwrap();
    assert_eq!((got.backwards, got.upside_down, got.vertical, got.annotative), (true, true, true, true));
    assert_eq!(got.big_font, "bigfont.shx");
    assert!((got.oblique - st.oblique).abs() < 1e-12);
    let plain = back.text_style("Plain").unwrap();
    assert_eq!((plain.backwards, plain.upside_down, plain.vertical, plain.annotative), (true, false, false, false));
}

/// Non-ASCII text in every kind of string the writer emits: CJK, Latin-1 and an astral
/// character (issue #164).
const INTL: &str = "图号 Ä°ø Ø 😀";

fn intl_text(value: &str) -> Text {
    Text {
        insert: Vec3::new(1.0, 1.0, 0.0),
        align_pt: None,
        height: 2.5,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    }
}

fn two_point_text_sample() -> Drawing {
    let mut drawing = Drawing::new_metric();
    let mut block = Block::new("Labels");
    let mut attribs = Vec::new();
    for (index, halign) in [HAlign::Aligned, HAlign::Fit].into_iter().enumerate() {
        for multiplier in [1.0, 2.0] {
            let text =
                Text { insert: Vec3::ZERO, align_pt: Some(Vec3::new(30.0 * multiplier, 4.0 * multiplier, 0.0)), halign, ..intl_text("SYNTHETIC") };
            drawing.add(&Space::Model, Common::default(), EntityKind::Text(text.clone())).unwrap();
            let attribute = Attrib {
                tag: format!("LABEL{index}_{multiplier}"),
                text,
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            };
            block.entities.push(Entity::new(Handle(0x500 + attribs.len() as u64), EntityKind::AttDef(attribute.clone())));
            attribs.push(attribute);
        }
    }
    drawing.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
    drawing
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert {
                block: "Labels".into(),
                insert: Vec3::ZERO,
                scale: Vec3::new(1.0, 1.0, 1.0),
                rotation: 0.0,
                attribs,
                cols: 1,
                rows: 1,
                col_spacing: 0.0,
                row_spacing: 0.0,
                clip: None,
            }),
        )
        .unwrap();
    drawing
}

fn two_point_texts(drawing: &Drawing) -> Vec<&Text> {
    let mut texts = Vec::new();
    for entity in drawing.model.iter() {
        match &entity.kind {
            EntityKind::Text(text) => texts.push(text),
            EntityKind::Insert(insert) => texts.extend(insert.attribs.iter().map(|attribute| &attribute.text)),
            _ => {}
        }
    }
    texts.extend(
        drawing
            .block("Labels")
            .unwrap()
            .entities
            .iter()
            .filter_map(|entity| if let EntityKind::AttDef(attribute) = &entity.kind { Some(&attribute.text) } else { None }),
    );
    texts
}

fn edit_two_point_texts(d: &mut Drawing, edit: impl Fn(&mut Text)) {
    fn store(store: &mut EntityStore, edit: &impl Fn(&mut Text)) {
        for handle in store.handles() {
            store.modify(handle, |e| match &mut e.kind {
                EntityKind::Text(t) => edit(t),
                EntityKind::AttDef(a) => edit(&mut a.text),
                EntityKind::Insert(i) => i.attribs.iter_mut().for_each(|a| edit(&mut a.text)),
                _ => {}
            });
        }
    }
    store(&mut d.model, &edit);
    for block in d.blocks.values_mut() {
        store(&mut std::sync::Arc::make_mut(block).entities, &edit);
    }
}

// Original synthetic DXF records with measurements deliberately different from our stroke font.
fn imported_two_point_text_sample() -> Drawing {
    let tags = craft_dxf::parse(write_dxf(&two_point_text_sample()).as_bytes()).unwrap();
    let mut altered = tags.clone();
    // Work on complete records, including their leading group 0.
    let starts: Vec<usize> = tags.iter().enumerate().filter_map(|(i, t)| (t.code == 0).then_some(i)).chain([tags.len()]).collect();
    for pair in starts.windows(2) {
        let record = &tags[pair[0]..pair[1]];
        if !matches!(record[0].str().as_ref(), "TEXT" | "ATTDEF" | "ATTRIB") {
            continue;
        }
        let number = |code| record.iter().find(|t| t.code == code).map(|t| t.str().parse::<f64>().unwrap()).unwrap_or(0.0);
        let distance = Vec2::new(number(10), number(20)).dist(Vec2::new(number(11), number(21)));
        let width = cadcraft_fonts::shape_stroke("SYNTHETIC", 2.5, 1.0, 0.0).width;
        let aligned = number(72) == 3.0;
        let code = if aligned { 40 } else { 41 };
        let dimension = if aligned { 2.5 } else { 1.0 } * distance / width * 1.15;
        for tag in &mut altered[pair[0]..pair[1]] {
            if tag.code == code {
                *tag = craft_dxf::Tag::new(code, craft_dxf::Value::Real(dimension));
            }
            if tag.code == 50 {
                *tag = craft_dxf::Tag::new(50, craft_dxf::Value::Real(0.0));
            }
        }
    }
    read_dxf(craft_dxf::write_ascii(&altered).as_bytes()).unwrap()
}

fn check_two_point_save(d: &Drawing, name: &str, recompute: bool, rotation: bool) {
    let saved = read(&write(d, name).unwrap(), name).unwrap();
    let before = two_point_texts(d);
    let after = two_point_texts(&saved);
    assert_eq!(after.len(), before.len());
    for (original, text) in before.into_iter().zip(&after) {
        if rotation {
            assert!((text.rotation - text.insert.xy().angle_to(text.align_pt.unwrap().xy())).abs() < 1e-10, "{name}: {text:?}");
        }
        if recompute {
            let width =
                cadcraft_fonts::shape_stroke_dir(&original.value, original.height, original.width_factor, original.oblique, Some(false)).width;
            let scale = original.insert.xy().dist(original.align_pt.unwrap().xy()) / width;
            let (height, factor) = if original.halign == HAlign::Aligned {
                (original.height * scale, original.width_factor)
            } else {
                (original.height, original.width_factor * scale)
            };
            assert!((text.height / height - 1.0).abs() < 1e-12, "height: {name}");
            assert!((text.width_factor / factor - 1.0).abs() < 1e-12, "width factor: {name}");
        } else {
            assert!((text.height - original.height).abs() < 1e-10, "{name}");
            assert!((text.width_factor - original.width_factor).abs() < 1e-10, "{name}");
        }
    }
    let again = read(&write(&saved, name).unwrap(), name).unwrap();
    for (first, second) in after.into_iter().zip(two_point_texts(&again)) {
        assert!((first.rotation - second.rotation).abs() < 1e-10, "{name}");
        assert!((first.height - second.height).abs() < 1e-10, "{name}");
        assert!((first.width_factor - second.width_factor).abs() < 1e-10, "{name}");
    }
}

fn two_point_formats() -> [&'static str; 2] {
    crate::dwg_worker::allow_in_process();
    ["fit.dxf", "fit.dwg"]
}

#[test]
fn two_point_imported_measurements_survive_save() {
    for name in two_point_formats() {
        check_two_point_save(&imported_two_point_text_sample(), name, false, false);
    }
}

#[test]
fn two_point_imported_rotation_follows_points() {
    for name in two_point_formats() {
        check_two_point_save(&imported_two_point_text_sample(), name, false, true);
    }
}

fn transform_two_point_sample(d: &mut Drawing, matrix: cadcraft_geom::Mat3) {
    // Transform the reference itself so attached attributes follow the production path.
    for handle in d.model.handles() {
        d.model.modify(handle, |entity| entity.kind.transform(&matrix));
    }
}

#[test]
fn two_point_imported_measurements_survive_move() {
    let mut d = imported_two_point_text_sample();
    transform_two_point_sample(&mut d, cadcraft_geom::Mat3::translate(Vec2::new(47.0, -19.0)));
    for name in two_point_formats() {
        check_two_point_save(&d, name, false, true);
    }
}

#[test]
fn two_point_imported_measurements_survive_rotate() {
    let mut d = imported_two_point_text_sample();
    transform_two_point_sample(&mut d, cadcraft_geom::Mat3::rotate_about(Vec2::new(7.0, -3.0), 0.73));
    for name in two_point_formats() {
        check_two_point_save(&d, name, false, true);
    }
}

#[test]
fn two_point_imported_measurements_follow_uniform_scale() {
    let mut d = imported_two_point_text_sample();
    let imported = d.clone();
    transform_two_point_sample(&mut d, cadcraft_geom::Mat3::scale_about(Vec2::new(7.0, -3.0), 2.0));
    for (before, scaled) in two_point_texts(&imported).into_iter().zip(two_point_texts(&d)).take(8) {
        assert!((scaled.height - before.height * 2.0).abs() < 1e-10);
        assert!((scaled.width_factor - before.width_factor).abs() < 1e-10);
    }
    for name in two_point_formats() {
        check_two_point_save(&d, name, false, true);
    }
}

#[test]
fn two_point_changed_fit_height_recomputes_measurements() {
    let mut d = imported_two_point_text_sample();
    edit_two_point_texts(&mut d, |t| t.height *= 1.4);
    for name in two_point_formats() {
        // Aligned height is derived from distance, so editing it alone preserves the import.
        let saved = read(&write(&d, name).unwrap(), name).unwrap();
        for (before, after) in two_point_texts(&d).into_iter().zip(two_point_texts(&saved)) {
            if before.halign == HAlign::Fit {
                let expected = cadcraft_render::fitted_text_entity(&d, before, &before.value);
                assert!((after.width_factor / expected.width_factor - 1.0).abs() < 1e-12);
            }
        }
    }
}

#[test]
fn two_point_imported_distance_uses_relative_tolerance() {
    let mut d = imported_two_point_text_sample();
    edit_two_point_texts(&mut d, |t| {
        let point = t.align_pt.as_mut().unwrap();
        point.x *= 1.0 + 0.5e-9;
        point.y *= 1.0 + 0.5e-9;
    });
    for name in two_point_formats() {
        check_two_point_save(&d, name, false, true);
    }
}

#[test]
fn two_point_changed_fitting_inputs_recompute_measurements() {
    for input in ["style", "oblique", "width factor"] {
        let mut d = imported_two_point_text_sample();
        edit_two_point_texts(&mut d, |t| match input {
            "style" => t.style = "Replacement".into(),
            "oblique" => t.oblique += 0.2,
            _ => t.width_factor *= 1.2,
        });
        for name in two_point_formats() {
            check_two_point_save(&d, name, true, true);
        }
    }
}

#[test]
fn two_point_changed_string_recomputes_measurements() {
    let mut d = imported_two_point_text_sample();
    edit_two_point_texts(&mut d, |t| t.value.push_str(" EDITED"));
    for name in two_point_formats() {
        check_two_point_save(&d, name, true, false);
    }
}

#[test]
fn two_point_changed_distance_scales_aligned_and_recomputes_fit() {
    let mut d = imported_two_point_text_sample();
    let imported = d.clone();
    edit_two_point_texts(&mut d, |t| t.align_pt.as_mut().unwrap().x *= 1.8);
    for name in two_point_formats() {
        let saved = read(&write(&d, name).unwrap(), name).unwrap();
        for ((before, edited), after) in two_point_texts(&imported).into_iter().zip(two_point_texts(&d)).zip(two_point_texts(&saved)) {
            if before.halign == HAlign::Aligned {
                let ratio = edited.insert.xy().dist(edited.align_pt.unwrap().xy()) / before.insert.xy().dist(before.align_pt.unwrap().xy());
                assert!((after.height / (before.height * ratio) - 1.0).abs() < 1e-12, "{name}");
            } else {
                let expected = cadcraft_render::fitted_text_entity(&d, edited, &edited.value);
                assert!((after.width_factor / expected.width_factor - 1.0).abs() < 1e-12, "{name}");
            }
        }
        check_two_point_save(&saved, name, false, true);
    }
}

#[test]
fn two_point_authored_text_recomputes_measurements() {
    for name in two_point_formats() {
        check_two_point_save(&two_point_text_sample(), name, true, false);
    }
}

#[test]
fn two_point_text_save_keeps_degenerate_and_unrelated_values() {
    for halign in [HAlign::Left, HAlign::Center, HAlign::Right, HAlign::Middle, HAlign::Aligned, HAlign::Fit] {
        for valign in [VAlign::Baseline, VAlign::Bottom] {
            for align_pt in [None, Some(Vec3::ZERO), Some(Vec3::new(30.0, 4.0, 0.0))] {
                if matches!(halign, HAlign::Aligned | HAlign::Fit) && align_pt.is_some_and(|point| point != Vec3::ZERO) {
                    continue;
                }
                let text = Text { insert: Vec3::ZERO, align_pt, halign, valign, rotation: 0.7, width_factor: 0.8, ..intl_text("SYNTHETIC") };
                let mut drawing = Drawing::new_metric();
                drawing.add(&Space::Model, Common::default(), EntityKind::Text(text.clone())).unwrap();
                let saved = read(&write(&drawing, "edge.dxf").unwrap(), "edge.dxf").unwrap();
                let back = first(&saved, |kind| if let EntityKind::Text(text) = kind { Some(text.clone()) } else { None });
                assert!((text.rotation - back.rotation).abs() < 1e-12);
                assert!((text.height - back.height).abs() < 1e-10);
                assert!((text.width_factor - back.width_factor).abs() < 1e-10);
            }
        }
    }
}

#[test]
fn two_point_imported_degenerate_geometry_keeps_edited_height() {
    for missing in [false, true] {
        let mut d = imported_two_point_text_sample();
        let handle = d.model.handles()[0];
        d.model.modify(handle, |entity| {
            if let EntityKind::Text(t) = &mut entity.kind {
                t.insert = Vec3::ZERO;
                t.align_pt = if missing { None } else { Some(Vec3::ZERO) };
                t.height = 2.0;
            }
        });
        let snapshot = &mut std::sync::Arc::make_mut(&mut d.foreign).text_fits.get_mut(&handle).unwrap()[0].0;
        snapshot.insert = Vec3::ZERO;
        snapshot.align_pt = if missing { None } else { Some(Vec3::ZERO) };
        snapshot.height = 2.0;
        let mut d = read(&write(&d, "edge.dxf").unwrap(), "edge.dxf").unwrap();
        let handle = d.model.handles()[0];
        let imported = first(&d, |kind| if let EntityKind::Text(t) = kind { Some(t.clone()) } else { None });
        assert_eq!(imported.align_pt, if missing { None } else { Some(Vec3::ZERO) });
        d.model.modify(handle, |entity| {
            if let EntityKind::Text(t) = &mut entity.kind {
                t.height = 4.0;
            }
        });
        let saved = read(&write(&d, "edge.dxf").unwrap(), "edge.dxf").unwrap();
        let text = first(&saved, |kind| if let EntityKind::Text(t) = kind { Some(t.clone()) } else { None });
        assert!((text.height - 4.0).abs() < 1e-10, "missing: {missing}");
    }
}

#[test]
fn two_point_imported_nonfinite_geometry_keeps_edited_height() {
    let mut d = imported_two_point_text_sample();
    let handle = d.model.handles()[0];
    d.model.modify(handle, |entity| {
        if let EntityKind::Text(t) = &mut entity.kind {
            assert_eq!(t.halign, HAlign::Aligned);
            t.insert = Vec3::ZERO;
            t.align_pt = Some(Vec3::new(f64::INFINITY, 0.0, 0.0));
            t.height = 4.0;
        }
    });
    let snapshot = &mut std::sync::Arc::make_mut(&mut d.foreign).text_fits.get_mut(&handle).unwrap()[0].0;
    snapshot.insert = Vec3::ZERO;
    snapshot.align_pt = Some(Vec3::new(f64::INFINITY, 0.0, 0.0));
    snapshot.height = 2.0;
    let saved = read(&write(&d, "edge.dxf").unwrap(), "edge.dxf").unwrap();
    let text = first(&saved, |kind| if let EntityKind::Text(t) = kind { Some(t.clone()) } else { None });
    assert!((text.height - 4.0).abs() < 1e-10);
}

#[test]
fn two_point_imported_empty_attdef_keeps_dimensions_when_points_move() {
    let mut d = imported_two_point_text_sample();
    let block = std::sync::Arc::make_mut(d.blocks.get_mut("Labels").unwrap());
    let handle = block.entities.handles()[0];
    block.entities.modify(handle, |entity| {
        if let EntityKind::AttDef(a) = &mut entity.kind {
            a.text.value.clear();
            a.text.insert = Vec3::ZERO;
            a.text.align_pt = Some(Vec3::new(10.0, 0.0, 0.0));
            a.text.height = 2.0;
            a.text.width_factor = 0.8;
        }
    });
    let snapshot = &mut std::sync::Arc::make_mut(&mut d.foreign).text_fits.get_mut(&handle).unwrap()[0].0;
    snapshot.value.clear();
    snapshot.insert = Vec3::ZERO;
    snapshot.align_pt = Some(Vec3::new(10.0, 0.0, 0.0));
    snapshot.height = 2.0;
    snapshot.width_factor = 0.8;
    let mut d = read(&write(&d, "empty.dxf").unwrap(), "empty.dxf").unwrap();
    let block = std::sync::Arc::make_mut(d.blocks.get_mut("Labels").unwrap());
    let handle = block.entities.handles()[0];
    block.entities.modify(handle, |entity| {
        if let EntityKind::AttDef(a) = &mut entity.kind {
            a.text.align_pt = Some(Vec3::new(0.0, 20.0, 0.0));
        }
    });
    let saved = read(&write(&d, "empty.dxf").unwrap(), "empty.dxf").unwrap();
    let entity = saved.block("Labels").unwrap().entities.iter().next().unwrap();
    let EntityKind::AttDef(a) = &entity.kind else { panic!("expected ATTDEF") };
    assert!((a.text.height - 2.0).abs() < 1e-10);
    assert!((a.text.width_factor - 0.8).abs() < 1e-10);
    assert!((a.text.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-10);
}

#[test]
fn two_point_changed_style_definition_recomputes_measurements() {
    let mut d = imported_two_point_text_sample();
    d.text_styles.iter_mut().find(|style| style.name.eq_ignore_ascii_case("Standard")).unwrap().backwards = true;
    for name in two_point_formats() {
        let saved = read(&write(&d, name).unwrap(), name).unwrap();
        for (before, after) in two_point_texts(&d).into_iter().zip(two_point_texts(&saved)) {
            let expected = cadcraft_render::fitted_text_entity(&d, before, &before.value);
            assert!((after.height - expected.height).abs() < 1e-9, "{name}");
            assert!((after.width_factor - expected.width_factor).abs() < 1e-9, "{name}");
        }
    }
}

#[test]
fn two_point_changed_justification_recomputes_measurements() {
    for horizontal in [true, false] {
        let mut d = imported_two_point_text_sample();
        edit_two_point_texts(&mut d, |t| {
            if horizontal {
                t.halign = if t.halign == HAlign::Fit { HAlign::Aligned } else { HAlign::Fit };
            } else {
                t.valign = VAlign::Middle;
            }
        });
        for name in two_point_formats() {
            check_two_point_save(&d, name, true, true);
        }
    }
}

#[test]
fn two_point_dwg_source_preserves_imported_measurements() {
    let imported = imported_two_point_text_sample();
    crate::dwg_worker::allow_in_process();
    let dwg = write(&imported, "source.dwg").unwrap();
    let reopened = read(&dwg, "source.dwg").unwrap();
    assert!(!reopened.foreign.text_fits.is_empty());
    for name in two_point_formats() {
        check_two_point_save(&reopened, name, false, true);
    }
}

#[test]
fn two_point_block_layout_and_empty_default() {
    let mut d = Drawing::new_metric();
    let mut block = Block::new("Labels");
    for (index, halign) in [HAlign::Aligned, HAlign::Fit].into_iter().enumerate() {
        let text = Text { halign, valign: VAlign::Middle, align_pt: Some(Vec3::new(30.0, 4.0, 0.0)), ..intl_text("SYNTHETIC") };
        block.entities.push(Entity::new(Handle(0x500 + index as u64), EntityKind::Text(text.clone())));
        d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Text(text)).unwrap();
        let empty = Text { halign, align_pt: Some(Vec3::new(30.0, 4.0, 0.0)), ..intl_text("") };
        block.entities.push(Entity::new(
            Handle(0x510 + index as u64),
            EntityKind::AttDef(Attrib {
                tag: "LABEL".into(),
                text: empty,
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            }),
        ));
    }
    d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
    for name in two_point_formats() {
        let saved = read(&write(&d, name).unwrap(), name).unwrap();
        for (before, after) in d.block("Labels").unwrap().entities.iter().zip(saved.block("Labels").unwrap().entities.iter()) {
            match (&before.kind, &after.kind) {
                (EntityKind::Text(a), EntityKind::Text(b)) => {
                    let expected = cadcraft_render::fitted_text_entity(&d, a, &a.value);
                    assert!((b.height - expected.height).abs() < 1e-9);
                    assert!((b.width_factor - expected.width_factor).abs() < 1e-9);
                }
                (EntityKind::AttDef(a), EntityKind::AttDef(b)) => {
                    assert!((a.text.height - b.text.height).abs() < 1e-9);
                    assert!((a.text.width_factor - b.text.width_factor).abs() < 1e-9);
                    assert!((b.text.rotation - b.text.insert.xy().angle_to(b.text.align_pt.unwrap().xy())).abs() < 1e-9);
                }
                _ => panic!("unexpected block entity"),
            }
        }
        let before = &d.layout("Layout1").unwrap().entities;
        let after = &saved.layout("Layout1").unwrap().entities;
        for (a, b) in before.iter().zip(after.iter()) {
            if let (EntityKind::Text(a), EntityKind::Text(b)) = (&a.kind, &b.kind) {
                let expected = cadcraft_render::fitted_text_entity(&d, a, &a.value);
                assert!((b.height - expected.height).abs() < 1e-9);
                assert!((b.width_factor - expected.width_factor).abs() < 1e-9);
            }
        }
        assert_eq!(before.len(), after.len());
    }
}

#[test]
fn two_point_nonuniform_insert_keeps_attribute_fit_in_its_stored_coordinates() {
    let mut d = two_point_text_sample();
    for h in d.model.handles() {
        d.model.modify(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.scale = Vec3::new(2.0, 0.5, 1.0);
            }
        });
    }
    for name in two_point_formats() {
        let saved = read(&write(&d, name).unwrap(), name).unwrap();
        let insert = saved.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None }).unwrap();
        let fit = insert.attribs.iter().find(|a| a.text.halign == HAlign::Fit).unwrap();
        let width = cadcraft_fonts::shape_stroke_dir(&fit.text.value, fit.text.height, fit.text.width_factor, fit.text.oblique, Some(false)).width;
        assert!((width - fit.text.insert.xy().dist(fit.text.align_pt.unwrap().xy())).abs() < 1e-9);
        assert!((insert.scale.x - 2.0).abs() < 1e-9 && (insert.scale.y - 0.5).abs() < 1e-9);
    }
}

fn intl_sample() -> Drawing {
    let mut d = Drawing::new_metric();
    let layer = format!("层 {INTL}");
    let block = format!("块 {INTL}");
    d.layers.push(Layer { name: layer.clone(), color: Color::Index(3), ..Layer::default() });
    let on = Common { layer: layer.clone(), ..Common::default() };
    d.add(&Space::Model, on.clone(), EntityKind::Text(intl_text(INTL))).unwrap();
    d.add(
        &Space::Model,
        on.clone(),
        EntityKind::MText(MText {
            insert: Vec3::new(5.0, 5.0, 0.0),
            height: 2.5,
            width: 30.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: format!("{INTL}\\P第二行 Ünïcødé"),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    )
    .unwrap();
    let def = Attrib {
        tag: "图号".into(),
        text: intl_text("默认"),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let mut b = Block::new(&block);
    b.entities.push(Entity::new(Handle(0x50), EntityKind::AttDef(def)));
    d.blocks.insert(block.clone(), std::sync::Arc::new(b));
    let att = Attrib {
        tag: "图号".into(),
        text: intl_text(INTL),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    d.add(
        &Space::Model,
        on,
        EntityKind::Insert(Insert {
            block,
            insert: Vec3::new(2.0, 2.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![att],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
    )
    .unwrap();
    d
}

fn assert_intl(back: &Drawing) {
    let layer = format!("层 {INTL}");
    let block = format!("块 {INTL}");
    assert_eq!(back.layer(&layer).map(|l| l.color), Some(Color::Index(3)));
    let text = first(back, |k| if let EntityKind::Text(t) = k { Some(t.value.clone()) } else { None });
    assert_eq!(text, INTL);
    let mtext = first(back, |k| if let EntityKind::MText(t) = k { Some(t.contents.clone()) } else { None });
    assert_eq!(mtext, format!("{INTL}\\P第二行 Ünïcødé"));
    let ins = first(back, |k| if let EntityKind::Insert(i) = k { Some(i.clone()) } else { None });
    assert_eq!(ins.block, block);
    assert_eq!(ins.attribs.len(), 1);
    assert_eq!(ins.attribs[0].tag, "图号");
    assert_eq!(ins.attribs[0].text.value, INTL);
    let b = back.block(&block).unwrap();
    let def = b.entities.iter().find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.clone()) } else { None }).unwrap();
    assert_eq!(def.tag, "图号");
    assert_eq!(def.text.value, "默认");
    assert!(back.model.iter().all(|e| e.common.layer == layer));
}

/// The writer declares R2000 (`AC1015`, `ANSI_1252`), where text is in the code page and not
/// UTF-8, so every non-ASCII character must be a `\U+XXXX` escape and the file pure ASCII.
#[test]
fn non_ascii_text_is_escaped_for_r2000_and_roundtrips() {
    let d = intl_sample();
    let text = write_dxf(&d);
    assert!(text.is_ascii(), "an AC1015 DXF must not contain UTF-8 bytes");
    let tags = craft_dxf::parse(text.as_bytes()).unwrap();
    let header = |name: &str| tags.windows(2).find(|w| w[0].code == 9 && w[0].str() == name).map(|w| w[1].str());
    assert_eq!(header("$ACADVER").as_deref(), Some("AC1015"));
    assert_eq!(header("$DWGCODEPAGE").as_deref(), Some("ANSI_1252"));
    // CJK, Latin-1 and a surrogate pair for the astral character.
    assert!(text.contains("\\U+56FE\\U+53F7 \\U+00C4\\U+00B0\\U+00F8 \\U+00D8 \\U+D83D\\U+DE00"));
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_intl(&back);
    // A second save writes the same text.
    assert_eq!(write_dxf(&back).matches("\\U+").count(), text.matches("\\U+").count());
}

/// Real R2007+ files are UTF-8 and older ones are in their code page; both still read.
#[test]
fn reads_utf8_and_code_page_text() {
    let file = |ver: &str, value: &[u8]| {
        let mut b =
            format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\n{ver}\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n0\n20\n0\n40\n1\n1\n")
                .into_bytes();
        b.extend_from_slice(value);
        b.extend_from_slice(b"\n0\nENDSEC\n0\nEOF\n");
        b
    };
    let value = |bytes: &[u8]| first(&read_dxf(bytes).unwrap(), |k| if let EntityKind::Text(t) = k { Some(t.value.clone()) } else { None });
    assert_eq!(value(&file("AC1032", INTL.as_bytes())), INTL);
    assert_eq!(value(&file("AC1015", b"Caf\xe9 \xd8 \\U+56FE\\U+53F7")), "Café Ø 图号");
}

/// Saving as DWG goes through this DXF and acadrust, which decodes the escapes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dwg_roundtrip_keeps_non_ascii_text() {
    crate::dwg_worker::allow_in_process();
    let back = read(&write(&intl_sample(), "x.dwg").unwrap(), "x.dwg").unwrap();
    assert_intl(&back);
}

#[test]
fn hostile_extension_data_never_panics() {
    let ent = |body: &str| format!("0\nSECTION\n2\nENTITIES\n{body}0\nENDSEC\n0\nEOF\n");
    let obj = |body: &str| format!("0\nSECTION\n2\nOBJECTS\n{body}0\nENDSEC\n0\nEOF\n");
    let cases = [
        // DSTYLE: unbalanced, odd counts, unknown codes, huge values, bad handles.
        ent("0\nDIMENSION\n5\nA0\n70\n0\n1001\nACAD\n1000\nDSTYLE\n1002\n{\n1070\n"),
        ent("0\nDIMENSION\n70\n0\n1001\nACAD\n1000\nDSTYLE\n1002\n{\n1070\n40\n1000\nnot a number\n1070\n271\n1070\n32767\n1070\n342\n1005\nZZZZ\n1070\n278\n1070\n-5\n1070\n176\n1070\n-32000\n1070\n9999\n1040\n1e308\n1002\n}\n"),
        ent("0\nDIMENSION\n70\n0\n1001\nACAD\n1000\nDSTYLE\n1002\n}\n1002\n{\n1002\n{\n"),
        // ASSOC: malformed links, missing handles, huge vertex index, nested braces.
        ent("0\nDIMENSION\n70\n1\n1001\nCADCRAFT\n1000\nASSOC\n1002\n{\n1002\n{\n1000\np13\n1070\n6\n1071\n-1\n1002\n}\n1002\n{\n1000\nbogus\n1005\n1\n1070\n0\n1002\n}\n1002\n{\n1000\np14\n1005\nFFFFFFFFFFFFFFFFFFFF\n1070\n4\n1002\n}\n1002\n{\n1000\np14\n1005\n2A\n1070\n6\n1071\n2147483647\n1002\n}\n"),
        ent("0\nDIMENSION\n70\n0\n1001\nCADCRAFT\n1000\nASSOC\n1002\n{\n1002\n{\n1002\n{\n1002\n{\n"),
        // Tables: enormous or negative counts, cells without bodies, spans past the edge.
        ent("0\nACAD_TABLE\n2\n*T1\n100\nAcDbTable\n91\n999999999\n92\n999999999\n171\n1\n0\nACAD_TABLE\n100\nAcDbTable\n91\n-4\n92\n3\n171\n"),
        ent("0\nACAD_TABLE\n100\nAcDbTable\n91\n2\n92\n2\n141\nnan\n142\n-1\n171\n1\n173\n1\n175\n99999\n176\n-3\n1\nx\n171\n171\n171\n171\n171\n2\nzzz\n1001\nCADCRAFT\n1000\nTABLE\n1040\n-1\n"),
        // Cell text heights (140): junk, huge, unbalanced value block.
        ent("0\nACAD_TABLE\n100\nAcDbTable\n91\n1\n92\n3\n171\n1\n140\nnan\n171\n1\n140\n-5\n301\nCELL_VALUE\n140\n1e308\n171\n1\n304\nACVALUE_END\n140\n1e999\n1\nx\n"),
        // DIMASSOC pointing at nothing, or at a non-dimension.
        format!(
            "{}{}",
            "0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n10\n10\n0\n20\n0\n11\n1\n21\n0\n0\nDIMENSION\n5\n11\n70\n0\n0\nENDSEC\n",
            "0\nSECTION\n2\nOBJECTS\n0\nDIMASSOC\n100\nAcDbDimAssoc\n330\n11\n90\n-1\n1\nAcDbOsnapPointRef\n72\n1\n331\n10\n1\nAcDbOsnapPointRef\n72\n6\n331\n10\n332\n99\n1\n1\n1\n0\nDIMASSOC\n100\nAcDbDimAssoc\n330\n10\n90\n3\n0\nDIMASSOC\n0\nENDSEC\n0\nEOF\n"
        ),
        // Constraint record: garbage, wrong version, deep nesting, unterminated.
        obj("0\nDICTIONARY\n5\nC\n3\nCADCRAFT_CONSTRAINTS\n350\nD\n0\nXRECORD\n5\nD\n1\n{\"version\":1,\"constraints\":[{\"id\":1,\"kind\":\"nope\"}]}\n"),
        obj(&format!("0\nDICTIONARY\n3\nCADCRAFT_CONSTRAINTS\n350\nD\n0\nXRECORD\n5\nD\n1\n{}\n", "[".repeat(5000))),
        obj("0\nDICTIONARY\n3\nCADCRAFT_CONSTRAINTS\n350\nD\n3\nX\n0\nXRECORD\n5\nD\n1\n{\"version\":99}\n"),
        obj("0\nDICTIONARY\n3\nCADCRAFT_CONSTRAINTS\n0\nXRECORD\n1\n{\"version\":1,\n"),
        // Table styles with junk numbers; DIMSTYLE with junk and dangling handles.
        obj("0\nDICTIONARY\n3\nS\n350\nE\n0\nTABLESTYLE\n5\nE\n40\n-7\n140\n0\n280\n9\n"),
        "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nDIMSTYLE\n0\nDIMSTYLE\n2\nX\n271\n99999\n340\nBAD\n342\n0\n343\nFFFF\n176\n70000\n278\n0\n278\n1114112\n77\n-1\n1001\nAcadAnnotative\n1000\nAnnotativeData\n1002\n{\n0\nSTYLE\n2\nS\n70\n-1\n71\n99999\n0\nENDTAB\n0\nENDSEC\n0\nEOF\n".to_string(),
    ];
    for t in &cases {
        if let Ok(d) = read(t.as_bytes(), "x.dxf") {
            let _ = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
            let _ = write_dxf(&d);
        }
    }
    // Huge but well-formed override lists are capped, not trusted.
    let mut big = String::from("0\nSECTION\n2\nENTITIES\n0\nDIMENSION\n70\n0\n1001\nACAD\n1000\nDSTYLE\n1002\n{\n");
    for _ in 0..50_000 {
        big.push_str("1070\n41\n1040\n0.5\n");
    }
    big.push_str("1002\n}\n0\nENDSEC\n0\nEOF\n");
    let d = read(big.as_bytes(), "x.dxf").unwrap();
    let dm = first(&d, |k| if let EntityKind::Dimension(x) = k { Some(x.clone()) } else { None });
    assert_eq!(dm.overrides.len(), 1);
}

/// Everything above in one drawing (also used for external validation).
fn extension_sample() -> Drawing {
    let mut d = sample();
    d.text_styles.push(TextStyle { name: "Romans".into(), font: "romans.shx".into(), backwards: true, annotative: true, ..TextStyle::default() });
    d.dim_styles.push(full_dim_style());
    d.table_styles.push(TableStyle { name: "Schedule".into(), text_height: 0.25, margin: 0.1, title: true, header: true, ..TableStyle::default() });
    d.add(&Space::Model, Common::default(), EntityKind::Table(table_sample())).unwrap();
    let l1 = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 30.0, 0.0), b: Vec3::new(0.0, 35.0, 0.0) })).unwrap();
    let l2 = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(8.0, 30.0, 0.0), b: Vec3::new(8.0, 35.0, 0.0) })).unwrap();
    let mut dm = dim(DimKind::Linear { rotation: 0.0 }, Vec3::new(0.0, 30.0, 0.0), Vec3::new(8.0, 30.0, 0.0));
    dm.style = "Mech".into();
    dm.assoc = vec![
        DimAssoc { point: "p13".into(), handle: l1, snap: AssocSnap::Start },
        DimAssoc { point: "p14".into(), handle: l2, snap: AssocSnap::Start },
    ];
    dm.overrides = serde_json::json!({"arrowBlock2": "_BoxFilled", "textColor": 2, "decimals": 1}).as_object().unwrap().clone();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
    let ci = d.add(&Space::Model, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(20.0, 30.0, 0.0), radius: 2.0 })).unwrap();
    let mut al = dim(DimKind::Aligned, Vec3::new(22.0, 30.0, 0.0), Vec3::new(8.0, 35.0, 0.0));
    al.assoc = vec![
        DimAssoc { point: "p13".into(), handle: ci, snap: AssocSnap::OnCircle { angle: 0.0 } },
        DimAssoc { point: "p14".into(), handle: l2, snap: AssocSnap::Intersection { other: l1 } },
    ];
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(al)).unwrap();
    parametric_sample(&mut d);
    d
}

#[test]
fn extension_sample_roundtrips_and_can_be_exported() {
    let d = extension_sample();
    let text = write_dxf(&d);
    if let Ok(path) = std::env::var("CADCRAFT_DXF_OUT") {
        std::fs::write(path, &text).unwrap();
    }
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.model.len(), d.model.len());
    assert_eq!(back.constraints, d.constraints);
    assert_eq!(back.dim_style("Mech"), d.dim_style("Mech"));
    let kinds = |d: &Drawing| d.model.iter().map(|e| e.kind.type_name()).collect::<Vec<_>>();
    assert_eq!(kinds(&back), kinds(&d));
}

/// DXF → DWG (acadrust) → DXF keeps what the DWG bridge supports: dimension styles with
/// arrow blocks, override and associativity xdata, the constraint XRECORD, tables and text
/// style flags. (TABLESTYLE objects do not survive the bridge.)
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dwg_roundtrip_keeps_extension_data() {
    crate::dwg_worker::allow_in_process();
    let d = extension_sample();
    let back = read(&write(&d, "x.dwg").unwrap(), "x.dwg").unwrap();
    assert_eq!(back.dim_style("Mech"), d.dim_style("Mech"));
    assert_eq!(back.constraints, d.constraints);
    assert_eq!(back.parametric, d.parametric);
    let dims =
        |d: &Drawing| d.model.iter().filter_map(|e| if let EntityKind::Dimension(x) = &e.kind { Some(x.clone()) } else { None }).collect::<Vec<_>>();
    let (a, b) = (dims(&d), dims(&back));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x.assoc, y.assoc);
        let st = DimStyle::default();
        assert_eq!(st.with_overrides(&x.overrides), st.with_overrides(&y.overrides));
    }
    assert_eq!(first(&back, |k| if let EntityKind::Table(x) = k { Some(x.clone()) } else { None }), table_sample());
    let r = back.text_style("Romans").unwrap();
    assert!(r.backwards && r.annotative);
}

#[test]
fn mleader_is_written_as_multileader() {
    let mut d = Drawing::new_metric();
    let text = cadcraft_doc::MText {
        insert: Vec3::new(12.0, 5.0, 0.0),
        height: 2.5,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        contents: "Note".into(),
        style: "Standard".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let m = cadcraft_doc::MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0)]],
        landing: Vec3::new(10.0, 5.0, 0.0),
        dogleg: 2.0,
        text: Some(text),
        style: "Standard".into(),
        arrow_size: 2.5,
        spline: false,
        block: None,
    };
    d.add(&Space::Model, Default::default(), EntityKind::MLeader(m.clone())).unwrap();
    // MULTILEADER is a 2007 entity (R2000/2004 files get LEADER + MTEXT).
    let back =
        crate::read(&crate::write_with(&d, "x.dxf", &crate::SaveOptions { version: Some(crate::Version::R2007), binary: false }).unwrap(), "x.dxf")
            .unwrap();
    assert!(back.model.iter().any(|e| matches!(&e.kind, EntityKind::MLeader(x) if *x == m)));
    assert!(!back.model.iter().any(|e| matches!(e.kind, EntityKind::Leader(_) | EntityKind::MText(_))));
}

#[test]
fn attdef_prompt_survives_dxf_roundtrip() {
    let mut d = Drawing::new_metric();
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.0,
        value: "X".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let attdef = |prompt: &str| {
        EntityKind::AttDef(Attrib {
            tag: "TAG1".into(),
            text: text.clone(),
            invisible: false,
            constant: false,
            prompt: prompt.into(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        })
    };
    d.add(&Space::Model, Default::default(), attdef("Enter value")).unwrap();
    d.add(&Space::Model, Default::default(), attdef("")).unwrap();
    let back = roundtrip(&d);
    let prompts: Vec<&str> =
        back.model.iter().filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.prompt.as_str()) } else { None }).collect();
    assert_eq!(prompts, vec!["Enter value", ""]);
}

#[test]
fn dimension_text_rotation_roundtrips() {
    let mut d = Drawing::new_imperial();
    let mut dm = dim(DimKind::Linear { rotation: 0.0 }, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
    dm.text_rotation = 30.0_f64.to_radians();
    let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm.clone())).unwrap();
    let back = roundtrip(&d);
    let EntityKind::Dimension(x) = &back.entity(h).unwrap().kind else { panic!("dimension expected") };
    assert!((x.text_rotation - dm.text_rotation).abs() < 1e-9, "got {}", x.text_rotation);
    // The anonymous block that renders the reopened dimension carries the same text angle.
    let b = x.block.as_deref().and_then(|n| back.block(n)).expect("dimension block");
    let rot = b.entities.iter().find_map(|e| if let EntityKind::MText(t) = &e.kind { Some(t.rotation) } else { None });
    assert!(rot.is_some_and(|r| (r - dm.text_rotation).abs() < 1e-9), "block text rotation {rot:?}");
}

/// Wipeout clip vertices are in image pixel space (origin top-left, y down): an asymmetric
/// boundary must keep its orientation, both through our reader and in the file itself.
#[test]
fn wipeout_boundary_keeps_its_orientation() {
    let mut d = Drawing::new_imperial();
    // A triangle with its apex at the top.
    let boundary = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 4.0)];
    d.add(&Space::Model, Common::default(), EntityKind::Wipeout(Wipeout { boundary: boundary.clone() })).unwrap();
    let text = write_dxf(&d);
    // The apex (0, 4) is at the top-left corner of the image: pixel (-0.5, -0.5).
    let pts: Vec<(f64, f64)> = {
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let mut v = Vec::new();
        for i in 0..lines.len().saturating_sub(3) {
            if lines[i] == "14" && lines[i + 2] == "24" {
                v.push((lines[i + 1].parse().unwrap(), lines[i + 3].parse().unwrap()));
            }
        }
        v
    };
    assert!(pts.iter().any(|&(x, y)| (x + 0.5).abs() < 1e-9 && (y + 0.5).abs() < 1e-9), "{pts:?}");
    let back = roundtrip(&d);
    let got = first(&back, |k| if let EntityKind::Wipeout(w) = k { Some(w.boundary.clone()) } else { None });
    assert_eq!(&got[..3], &boundary[..]);
}

#[test]
fn arc_length_dimension_keeps_its_kind_and_centre_on_roundtrip() {
    let mut d = Drawing::new_metric();
    // Arc of radius 10 centred off the origin, so a missing centre would read back as zero.
    let mut al = dim(DimKind::ArcLength, Vec3::new(15.0, 5.0, 0.0), Vec3::new(5.0, 15.0, 0.0));
    al.p15 = Vec3::new(5.0, 5.0, 0.0);
    let h = d.add(&Space::Model, Default::default(), EntityKind::Dimension(al)).unwrap();
    let text = write_dxf(&d);
    // A standard aligned DIMENSION record (type 1 | 32), so other programs can read it.
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    assert!(lines.windows(2).any(|w| w == ["70", "33"]) && !lines.windows(2).any(|w| w == ["70", "40"]), "{text}");
    let back = read_dxf(text.as_bytes()).unwrap();
    match &back.entity(h).unwrap().kind {
        EntityKind::Dimension(x) => {
            assert!(matches!(x.kind, DimKind::ArcLength));
            assert_eq!(x.p15, Vec3::new(5.0, 5.0, 0.0));
        }
        _ => panic!("not a dimension"),
    }
    // And through DWG.
    let dwg = craft_dwg::dxf_to_dwg(text.as_bytes()).unwrap();
    let back = read_dxf(&craft_dwg::dwg_to_dxf(&dwg).unwrap()).unwrap();
    let dims: Vec<_> = back.model.iter().filter_map(|e| if let EntityKind::Dimension(x) = &e.kind { Some(x.clone()) } else { None }).collect();
    assert_eq!(dims.len(), 1);
    assert!(matches!(dims[0].kind, DimKind::ArcLength), "{:?}", dims[0].kind);
    assert!((dims[0].p15 - Vec3::new(5.0, 5.0, 0.0)).len() < 1e-9);
}

/// Two gradient hatches (true colours, shifted, rotated; index colours, centered) and a plain
/// solid hatch over the same square.
fn gradient_sample() -> (Drawing, Vec<Option<Gradient>>) {
    let mut d = Drawing::new_metric();
    let square = vec![
        PolyVertex::new(Vec2::ZERO),
        PolyVertex::new(Vec2::new(10.0, 0.0)),
        PolyVertex::new(Vec2::new(10.0, 10.0)),
        PolyVertex::new(Vec2::new(0.0, 10.0)),
    ];
    let gradients = vec![
        Some(Gradient {
            name: "LINEAR".into(),
            color1: Color::True(cadcraft_color::Rgb(255, 0, 0)),
            color2: Color::True(cadcraft_color::Rgb(0, 0, 255)),
            angle: 30f64.to_radians(),
            centered: false,
        }),
        Some(Gradient { name: "CURVED".into(), color1: Color::Index(5), color2: Color::ByLayer, angle: 0.0, centered: true }),
        None,
    ];
    for g in &gradients {
        let h = Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops: vec![HatchLoop { vertices: square.clone(), outer: true, boundary_flags: Some(3), sources: Vec::new() }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: g.clone(),
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).unwrap();
    }
    (d, gradients)
}

fn hatches(d: &Drawing) -> Vec<Hatch> {
    d.model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).collect()
}

/// `d` as an R2004 DXF, the first version with gradient groups, in ASCII with `\U+` escapes.
fn dxf_2004(d: &Drawing) -> String {
    craft_dxf::write_ascii(&dxf_write::tags(d, Version::R2004))
}

/// #4756: AutoCAD refuses a DXF 2000 with gradient groups, so only 2004 and later have them; the
/// gradient comes back from the xdata. The DWG bridge's R2000 text keeps them for the DWG writer.
#[test]
fn gradient_groups_start_at_dxf_2004() {
    let (d, gradients) = gradient_sample();
    // How many hatches have any of the gradient groups.
    let native = |text: &str| {
        let pairs = dxf_pairs(text);
        let is_native = |p: &(String, String)| matches!(p.0.parse::<i32>(), Ok(63 | 421 | 450..=470));
        dxf_records(&pairs, "HATCH").into_iter().filter(|h| h.iter().any(is_native)).count()
    };
    for (version, count) in [(Version::R2000, 0), (Version::R2004, 2), (Version::R2018, 2)] {
        let bytes = write_with(&d, "g.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
        assert_eq!(native(std::str::from_utf8(&bytes).unwrap()), count, "{version:?}");
        let back = read(&bytes, "g.dxf").unwrap();
        assert_eq!(hatches(&back).into_iter().map(|h| h.gradient).collect::<Vec<_>>(), gradients, "{version:?}");
    }
    for version in Version::ALL {
        assert_eq!(native(&dxf_write::dwg_bridge(&d, version).unwrap().0), 2, "DWG {version:?}");
    }
}

/// Issue #80: a DXF save/reopen keeps each hatch's gradient (name, both colours, angle and
/// centered setting) as native HATCH groups 450–470, and a plain solid stays plain.
#[test]
fn gradient_hatch_roundtrips_through_dxf() {
    let (d, gradients) = gradient_sample();
    let text = dxf_2004(&d);
    for code in ["450", "451", "452", "453", "460", "461", "462", "463", "421", "470"] {
        assert!(text.lines().any(|l| l.trim() == code), "missing group {code}");
    }
    let back = read_dxf(text.as_bytes()).unwrap();
    let (a, b) = (hatches(&d), hatches(&back));
    assert_eq!(b.len(), gradients.len());
    for ((x, y), g) in a.iter().zip(&b).zip(&gradients) {
        assert_eq!(&y.gradient, g);
        assert_eq!(x.loops, y.loops);
    }
    assert_eq!(roundtrip(&back).model.iter().map(|e| &e.kind).collect::<Vec<_>>(), back.model.iter().map(|e| &e.kind).collect::<Vec<_>>());
}

/// R2000 readers and DWG conversions drop the native groups; CADCraft's xdata copy restores the
/// gradient. When native groups are present (another program may have edited them) they win.
#[test]
fn gradient_falls_back_to_xdata_and_native_groups_win() {
    let (d, gradients) = gradient_sample();
    let text = dxf_2004(&d);
    // Strip groups 450–470 and 63/421 (pairs of lines) from every entity.
    let lines: Vec<&str> = text.lines().collect();
    let mut stripped = String::new();
    for pair in lines.chunks(2) {
        let code = pair.first().map(|c| c.trim().parse::<i32>().unwrap_or(-1)).unwrap_or(-1);
        if (450..=470).contains(&code) || code == 63 || code == 421 {
            continue;
        }
        for l in pair {
            stripped.push_str(l);
            stripped.push('\n');
        }
    }
    assert!(!stripped.lines().any(|l| l.trim() == "450"));
    let back = read_dxf(stripped.as_bytes()).unwrap();
    assert_eq!(hatches(&back).into_iter().map(|h| h.gradient).collect::<Vec<_>>(), gradients);

    // Native groups edited elsewhere (new angle, colour, name) take precedence over stale xdata.
    let edited = text.replacen("470\r\nLINEAR", "470\r\nSPHERICAL", 1).replacen("421\r\n16711680", "421\r\n65280", 1);
    assert_ne!(edited, text);
    let back = read_dxf(edited.as_bytes()).unwrap();
    let g = hatches(&back).into_iter().next().and_then(|h| h.gradient).unwrap();
    assert_eq!(g.name, "SPHERICAL");
    assert_eq!(g.color1, Color::True(cadcraft_color::Rgb(0, 255, 0)));
}

/// Issue #80: DWG saves (R2000, which has no native gradient fields) keep the gradient too.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gradient_hatch_roundtrips_through_dwg() {
    crate::dwg_worker::allow_in_process();
    let (d, gradients) = gradient_sample();
    let back = read(&write(&d, "x.dwg").unwrap(), "x.dwg").unwrap();
    let hs = hatches(&back);
    assert_eq!(hs.iter().map(|h| h.gradient.clone()).collect::<Vec<_>>(), gradients);
    assert_eq!(hs.iter().map(|h| h.loops.clone()).collect::<Vec<_>>(), hatches(&d).into_iter().map(|h| h.loops).collect::<Vec<_>>());
}

#[test]
fn hostile_gradient_groups_never_panic() {
    let hatch = |tail: &str| {
        format!(
            "0\nSECTION\n2\nENTITIES\n0\nHATCH\n2\nSOLID\n70\n1\n91\n1\n92\n2\n72\n0\n73\n1\n93\n3\n10\n0\n20\n0\n10\n1\n20\n0\n10\n1\n20\n1\n98\n0\n{tail}0\nENDSEC\n0\nEOF\n"
        )
    };
    let cases = [
        // Native: absurd counts, colour records past two, out-of-range ACI/true colours, NaN.
        hatch(
            "450\n1\n453\n2147483647\n460\nnan\n461\ninf\n463\n0\n63\n99999\n421\n-1\n463\n1\n63\n-32768\n421\n99999999999\n463\n2\n63\n3\n463\n7\n470\n\n",
        ),
        // Native flag only, or a non-gradient flag, or groups out of order.
        hatch("450\n1\n"),
        hatch("450\n-7\n470\nX\n"),
        hatch("421\n255\n63\n1\n463\n0\n450\n1\n470\nLINEAR\n"),
        // Xdata: missing values, junk colour names, huge numbers.
        hatch("1001\nCADCRAFT\n1000\nGRADIENT\n"),
        hatch("1001\nCADCRAFT\n1000\nGRADIENT\n1000\nX\n1040\n1e308\n1070\n-1\n1000\nnot a colour\n1000\n999,999,999\n"),
        hatch("1001\nCADCRAFT\n1000\nGRADIENT\n1040\nnan\n1001\nACAD\n1000\n\n"),
    ];
    for t in &cases {
        let d = read(t.as_bytes(), "x.dxf").unwrap();
        for h in hatches(&d) {
            if let Some(g) = &h.gradient {
                assert!(g.angle.is_finite());
            }
        }
        let _ = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
        for text in [write_dxf(&d), dxf_2004(&d)] {
            let back = read_dxf(text.as_bytes()).unwrap();
            assert_eq!(
                hatches(&back).into_iter().map(|h| h.gradient).collect::<Vec<_>>(),
                hatches(&d).into_iter().map(|h| h.gradient).collect::<Vec<_>>()
            );
        }
    }
}

/// The native 470 group keeps a long name whole; the xdata copy is cut to 255 bytes at a
/// character boundary.
#[test]
fn long_gradient_name_is_cut_only_in_xdata() {
    let name = "Ä".repeat(200);
    let mut d = Drawing::new_metric();
    let mut h = hatches(&gradient_sample().0).into_iter().next().unwrap();
    if let Some(g) = &mut h.gradient {
        g.name = name.clone();
    }
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).unwrap();
    let text = dxf_2004(&d);
    let lines: Vec<&str> = text.lines().collect();
    // Non-ASCII text is written as \U+ escapes (R2004 files are ANSI).
    assert!(lines.contains(&"\\U+00C4".repeat(200).as_str()));
    assert!(lines.contains(&"\\U+00C4".repeat(127).as_str()));
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(hatches(&back).into_iter().next().and_then(|h| h.gradient).unwrap().name, name);
}

#[test]
fn wipeout_survives_dxf_roundtrip() {
    let mut d = Drawing::new_imperial();
    let boundary = vec![Vec2::new(2.0, 3.0), Vec2::new(12.0, 3.0), Vec2::new(12.0, 13.0), Vec2::new(2.0, 13.0)];
    d.add(&Space::Model, Common::default(), EntityKind::Wipeout(Wipeout { boundary: boundary.clone() })).unwrap();
    let back = roundtrip(&d);
    let got = first(&back, |k| if let EntityKind::Wipeout(w) = k { Some(w.boundary.clone()) } else { None });
    // The DXF polygon is closed, so the first vertex is repeated at the end.
    assert_eq!(got.len(), 5);
    assert_eq!(&got[..4], &boundary[..]);
    assert_eq!(got[4], boundary[0]);
}

#[test]
fn autocad_header_dim_variables_are_not_overrides() {
    // AutoCAD writes the current style's values as $DIM* header variables; reading them back must
    // not turn them into style overrides for new dimensions (issue #66).
    use crate::dxf_ext::{K, dim_code};
    let mut d = Drawing::new_imperial();
    d.text_styles.push(TextStyle { name: "Romans".into(), font: "romans.shx".into(), ..TextStyle::default() });
    d.dim_styles.push(full_dim_style());
    d.header.set_str("DIMSTYLE", "Mech");
    d.header.set_f64("DIMSCALE", full_dim_style().scale);
    let st = serde_json::to_value(full_dim_style()).unwrap();
    let mut vars = String::new();
    for (var, field) in DIMVARS {
        let Some((_, kind)) = dim_code(field) else { continue };
        let v = &st[*field];
        let (code, val) = match kind {
            K::Real => (40, v.as_f64().unwrap().to_string()),
            K::Int => (70, v.as_i64().unwrap().to_string()),
            K::Bool => (70, i64::from(v.as_bool().unwrap()).to_string()),
            K::Color => (70, serde_json::from_value::<Color>(v.clone()).unwrap().to_aci().to_string()),
            K::Char => (70, u32::from(v.as_str().unwrap().chars().next().unwrap()).to_string()),
            K::Str => (1, v.as_str().unwrap().to_string()),
            // Names as AutoCAD may spell them.
            K::Block => (1, v.as_str().unwrap().to_ascii_uppercase()),
            K::TextStyle => (7, v.as_str().unwrap().to_ascii_uppercase()),
            K::Linetype => (6, v.as_str().unwrap().to_string()),
            K::Angle => (40, v.as_f64().unwrap().to_radians().to_string()),
        };
        vars.push_str(&format!("  9\r\n${var}\r\n{code}\r\n{val}\r\n"));
    }
    let text = write_dxf(&d).replacen("HEADER\r\n", &format!("HEADER\r\n{vars}"), 1);
    let back = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.header.str("DIMDSEP", ""), ",");
    assert!(back.header.get("DIMTXT").is_some() && back.header.get("DIMCLRD").is_some());
    assert_eq!(back.dim_overrides(), serde_json::Map::new());
    // A variable that really differs from the style is an override. CADCraft writes the current
    // style's variables in the header too (#1051), so both copies change.
    let text = text.replacen("$DIMDEC\r\n70\r\n3\r\n", "$DIMDEC\r\n70\r\n5\r\n", 1).replacen("$DIMDEC\r\n 70\r\n3\r\n", "$DIMDEC\r\n 70\r\n5\r\n", 1);
    assert_eq!(read_dxf(text.as_bytes()).unwrap().dim_overrides().get("decimals"), Some(&serde_json::json!(5)));
}

#[test]
fn dim_variable_overrides_are_saved_in_the_header() {
    // DIMTAD, DIMDEC and DIMTIH set with SETVAR are overrides of the current style kept in the
    // header; saving wrote the style's values instead, so they were lost on reopening (#3100).
    let mut d = Drawing::new_imperial();
    let st = serde_json::to_value(d.dim_style(&d.header.str("DIMSTYLE", "Standard")).unwrap()).unwrap();
    let tad = if st["textAbove"].as_i64() == Some(1) { 0 } else { 1 };
    let dec = if st["decimals"].as_i64() == Some(2) { 3 } else { 2 };
    let tih = i64::from(st["textInsideHorizontal"].as_bool() != Some(false)) ^ 1;
    d.header.set_i64("DIMTAD", tad);
    d.header.set_i64("DIMDEC", dec);
    d.header.set_i64("DIMTIH", tih);
    let want = d.dim_overrides();
    assert_eq!(want.len(), 3, "{want:?}");
    let back = roundtrip(&d);
    assert_eq!(back.header.get("DIMTAD").and_then(HVal::as_i64), Some(tad));
    assert_eq!(back.header.get("DIMDEC").and_then(HVal::as_i64), Some(dec));
    assert_eq!(back.header.get("DIMTIH").and_then(HVal::as_i64), Some(tih));
    assert_eq!(back.dim_overrides(), want);
    // The style itself is unchanged: the values are overrides, not edits.
    assert_eq!(serde_json::to_value(back.dim_style("Standard").unwrap()).unwrap(), st);
}

#[test]
fn mirrored_insert_extrusion_maps_to_negative_x_scale() {
    // A block reference mirrored in AutoCAD is stored with extrusion (0,0,-1); its insertion point,
    // scale and rotation are in that OCS, where x runs the other way: OCS (-10,5) is WCS (10,5).
    let text = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n2\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
                0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\n0\n2\nB\n10\n-10\n20\n5\n50\n90\n210\n0\n220\n0\n230\n-1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "m.dxf").unwrap();
    let ins = first(&d, |k| if let EntityKind::Insert(i) = k { Some(i.clone()) } else { None });
    assert!((ins.insert.x - 10.0).abs() < 1e-9 && (ins.insert.y - 5.0).abs() < 1e-9, "{:?}", ins.insert);
    assert_eq!((ins.scale.x, ins.scale.y), (-1.0, 1.0));
    assert!((ins.rotation + std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{}", ins.rotation);
    // In the OCS the line (0,0)-(2,0) turned by 90° runs from (-10,5) to (-10,7); mirrored into the WCS
    // that is (10,5)-(10,7). The same follows from T(10,5)·R(-90°)·S(-1,1): (2,0) → (-2,0) → (0,2) → (10,7).
    let b = d.extents(&Space::Model);
    for (got, want) in [(b.min.x, 10.0), (b.min.y, 5.0), (b.max.x, 10.0), (b.max.y, 7.0)] {
        assert!((got - want).abs() < 1e-9, "extents {b:?}");
    }
    // Written back in the WCS (negative x scale, no extrusion), it reads back in the same place.
    let b2 = roundtrip(&d).extents(&Space::Model);
    assert!((b2.min - b.min).len() < 1e-9 && (b2.max - b.max).len() < 1e-9, "{b2:?} vs {b:?}");
}

#[test]
fn mirrored_ellipse_extrusion_reverses_parameters() {
    // Extrusion (0,0,-1) flips the minor axis (extrusion × major): parameters 0..90° of the ellipse
    // centred at the origin with major (2,0) and ratio 0.5 run from (2,0) to (0,-1), not (0,1).
    let text = "0\nSECTION\n2\nENTITIES\n0\nELLIPSE\n8\n0\n10\n0\n20\n0\n11\n2\n21\n0\n40\n0.5\n41\n0\n42\n1.5707963267948966\n\
                210\n0\n220\n0\n230\n-1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "e.dxf").unwrap();
    let b = d.extents(&Space::Model);
    for (got, want) in [(b.min.x, 0.0), (b.min.y, -1.0), (b.max.x, 2.0), (b.max.y, 0.0)] {
        assert!((got - want).abs() < 1e-6, "extents {b:?}");
    }
}

#[test]
fn mirrored_2d_polyline_extrusion_flips_x_and_bulge() {
    // R12-style 2D POLYLINE vertices are OCS like LWPOLYLINE: with extrusion (0,0,-1), OCS (1,0) is WCS
    // (-1,0) and a counter-clockwise bulge turns clockwise.
    let text = "0\nSECTION\n2\nENTITIES\n0\nPOLYLINE\n8\n0\n66\n1\n70\n0\n210\n0\n220\n0\n230\n-1\n\
                0\nVERTEX\n8\n0\n10\n1\n20\n0\n42\n1\n0\nVERTEX\n8\n0\n10\n3\n20\n0\n0\nSEQEND\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    let got: Vec<(f64, f64, f64)> = p.vertices.iter().map(|v| (v.p.x, v.p.y, v.bulge)).collect();
    assert_eq!(got, vec![(-1.0, 0.0, -1.0), (-3.0, 0.0, 0.0)]);
}

/// Objects whose normal is 0,0,-1, at OCS height 5 and most of them 2 thick, keep their world height
/// and the side they extrude to through a save. They are written with no normal (along Z), so an
/// elevation or a thickness written as read put a polyline or a hatch at Z +5 instead of -5, and
/// extruded a circle, point, solid or text up instead of down (AutoCAD 2024 opening the saved file,
/// measured). A line writes its normal, and keeps its thickness as read. The same objects facing up
/// (no normal, and 0,0,1) keep +5 and +2: only a normal pointing down Z changes the sign.
#[test]
fn mirrored_objects_keep_their_world_height_and_thickness_side() {
    let records = |normal: &str| {
        format!(
            "0\nLWPOLYLINE\n8\n0\n90\n2\n70\n0\n38\n5\n39\n2\n{normal}10\n0\n20\n0\n42\n0.5\n10\n-10\n20\n0\n\
             0\nPOLYLINE\n8\n0\n66\n1\n70\n0\n10\n0\n20\n0\n30\n5\n{normal}0\nVERTEX\n8\n0\n10\n0\n20\n10\n0\nVERTEX\n8\n0\n10\n-10\n20\n10\n0\nSEQEND\n\
             0\nCIRCLE\n8\n0\n10\n-10\n20\n5\n30\n5\n40\n5\n39\n2\n{normal}\
             0\nARC\n8\n0\n10\n-30\n20\n5\n30\n5\n40\n5\n50\n180\n51\n270\n{normal}\
             0\nPOINT\n8\n0\n10\n-40\n20\n0\n30\n5\n39\n2\n{normal}\
             0\nSOLID\n8\n0\n10\n50\n20\n0\n30\n5\n11\n60\n21\n0\n31\n5\n12\n50\n22\n5\n32\n5\n13\n60\n23\n5\n33\n5\n39\n2\n{normal}\
             0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n5\n{normal}2\nSOLID\n70\n1\n71\n0\n91\n1\n92\n2\n72\n0\n73\n1\n93\n4\n\
             10\n70\n20\n0\n10\n80\n20\n0\n10\n80\n20\n5\n10\n70\n20\n5\n97\n0\n75\n0\n76\n1\n98\n0\n\
             0\nTEXT\n8\n0\n10\n-90\n20\n0\n30\n5\n40\n2\n1\nA\n39\n2\n{normal}\
             0\nLINE\n8\n0\n39\n2\n10\n0\n20\n20\n30\n3\n11\n10\n21\n20\n31\n3\n{normal}"
        )
    };
    let (down, up) = ("210\n0\n220\n0\n230\n-1\n", "210\n0\n220\n0\n230\n1\n");
    let text = format!("0\nSECTION\n2\nENTITIES\n{}{}{}0\nENDSEC\n0\nEOF\n", records(down), records(""), records(up));
    // Each object's kind, world height and thickness along world Z.
    let place = |d: &Drawing| -> Vec<(&'static str, f64, f64)> {
        d.model
            .iter()
            .map(|e| {
                let n = e.common.extrusion.z.signum();
                let (kind, z) = match &e.kind {
                    EntityKind::LwPolyline(p) => ("polyline", n * p.elevation),
                    EntityKind::Circle(c) => ("circle", c.center.z),
                    EntityKind::Arc(a) => ("arc", a.center.z),
                    EntityKind::Point(p) => ("point", p.p.z),
                    EntityKind::Solid(s) => ("solid", s.corners[0].z),
                    EntityKind::Hatch(h) => ("hatch", n * h.elevation),
                    EntityKind::Text(t) => ("text", t.insert.z),
                    EntityKind::Line(l) => ("line", l.a.z),
                    _ => ("other", f64::NAN),
                };
                (kind, z, n * e.common.thickness)
            })
            .collect()
    };
    let d = read(text.as_bytes(), "m.dxf").unwrap();
    let mut want = vec![
        ("polyline", -5.0, -2.0),
        ("polyline", -5.0, 0.0),
        ("circle", -5.0, -2.0),
        ("arc", -5.0, 0.0),
        ("point", 5.0, -2.0),
        ("solid", -5.0, -2.0),
        ("hatch", -5.0, 0.0),
        ("text", -5.0, -2.0),
        ("line", 3.0, -2.0),
    ];
    let facing_up = [
        ("polyline", 5.0, 2.0),
        ("polyline", 5.0, 0.0),
        ("circle", 5.0, 2.0),
        ("arc", 5.0, 0.0),
        ("point", 5.0, 2.0),
        ("solid", 5.0, 2.0),
        ("hatch", 5.0, 0.0),
        ("text", 5.0, 2.0),
        ("line", 3.0, 2.0),
    ];
    want.extend(facing_up);
    want.extend(facing_up);
    assert_eq!(place(&d), want, "as read");
    let out = write(&d, "m.dxf").unwrap();
    assert_eq!(place(&read(&out, "m.dxf").unwrap()), want, "after a save");
    let pairs = dxf_pairs(std::str::from_utf8(&out).unwrap());
    let lines: Vec<_> = dxf_records(&pairs, "LINE").into_iter().map(|l| (group(l, "39"), group(l, "230"))).collect();
    assert_eq!(lines, [(Some("2.0"), Some("-1.0")), (Some("2.0"), None), (Some("2.0"), None)]);
}

#[test]
fn mirrored_hatch_extrusion_flips_boundary() {
    // HATCH boundaries are OCS: the square (1,0)..(3,2) under extrusion (0,0,-1) lies at (-3,0)..(-1,2).
    let text = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n-1\n2\nSOLID\n70\n1\n71\n0\n91\n1\n\
                92\n2\n72\n0\n73\n1\n93\n4\n10\n1\n20\n0\n10\n3\n20\n0\n10\n3\n20\n2\n10\n1\n20\n2\n97\n0\n75\n0\n76\n1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "h.dxf").unwrap();
    let b = d.extents(&Space::Model);
    for (got, want) in [(b.min.x, -3.0), (b.min.y, 0.0), (b.max.x, -1.0), (b.max.y, 2.0)] {
        assert!((got - want).abs() < 1e-9, "extents {b:?}");
    }
}

/// Issue #3120: a mirrored HATCH's pattern lines mirror with its boundary. The file draws one
/// line at 55° from (1, 0.5) with offset (-0.2, 0.3) in its OCS; under extrusion (0,0,-1) that
/// is a line at 125° from (-1, 0.5) with offset (0.2, 0.3) in the world. Before, only the hatch
/// angle was mirrored and the line stayed at 55° - 10° + 170° = 215° (35°), off its true slant.
#[test]
fn mirrored_hatch_mirrors_its_pattern_lines() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n-1\n2\nMYPAT\n70\n0\n71\n0\n91\n1\n\
                92\n2\n72\n0\n73\n1\n93\n4\n10\n1\n20\n0\n10\n3\n20\n0\n10\n3\n20\n2\n10\n1\n20\n2\n97\n0\n75\n0\n76\n1\n\
                52\n10\n41\n2\n77\n0\n78\n1\n53\n55\n43\n1\n44\n0.5\n45\n-0.2\n46\n0.3\n79\n2\n49\n0.5\n49\n-0.25\n98\n0\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "h.dxf").unwrap();
    let h = first(&d, |k| if let EntityKind::Hatch(h) = k { Some(h.clone()) } else { None });
    assert!((h.angle.to_degrees() - 170.0).abs() < 1e-9, "hatch angle {}", h.angle.to_degrees());
    let [l] = h.pattern_lines.as_slice() else { panic!("one pattern line: {:?}", h.pattern_lines) };
    // The line in the world, the way the renderer and the writer place it.
    let ang = l.angle.to_radians() + h.angle;
    let base = h.origin + Vec2::new(l.origin.0, l.origin.1).rotate(h.angle) * h.scale;
    let offset = Vec2::new(l.delta.0, l.delta.1).rotate(ang) * h.scale;
    let dir = cadcraft_geom::norm_angle(ang).to_degrees();
    assert!((dir - 125.0).abs() < 1e-9, "line direction {dir}");
    assert!(base.near(Vec2::new(-1.0, 0.5), 1e-9), "base point {base:?}");
    assert!(offset.near(Vec2::new(0.2, 0.3), 1e-9), "offset {offset:?}");
    let dashes: Vec<f64> = l.dashes.iter().map(|d| d * h.scale).collect();
    assert_eq!(dashes, vec![0.5, -0.25]);
}

/// A mirrored gradient HATCH (extrusion (0,0,-1)) mirrors its drawn highlight along with its
/// boundary for every shape, centred and off-centre, on read and after saving back to a +Z DXF.
#[test]
fn mirrored_hatch_mirrors_its_gradient_angle() {
    use cadcraft_color::{Rgb, aci_rgb};
    use cadcraft_render::{DisplayList, Kind, Options, build};
    let highlight = |d: &Drawing, peak: Rgb| {
        let l: DisplayList = build(d, &Space::Model, &Options::default());
        let dist = |x: Rgb| {
            (i32::from(x.0) - i32::from(peak.0)).abs() + (i32::from(x.1) - i32::from(peak.1)).abs() + (i32::from(x.2) - i32::from(peak.2)).abs()
        };
        let best = l.prims.iter().skip(1).filter(|p| p.kind == Kind::Tris).min_by_key(|p| dist(p.color)).expect("steps");
        let pts: Vec<Vec2> =
            l.prims.iter().filter(|p| p.kind == Kind::Tris && p.color == best.color).flat_map(|p| l.points(p).iter().copied()).collect();
        pts.iter().fold(Vec2::ZERO, |a, p| a + *p) * (1.0 / pts.len() as f64)
    };
    let dxf = |nz: f64, name: &str, rad: f64, centered: bool| {
        let shift = if centered { 0 } else { 1 };
        format!(
            "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n{nz}\n\
             2\nSOLID\n70\n1\n71\n0\n91\n1\n92\n2\n72\n0\n73\n1\n93\n4\n\
             10\n10\n20\n0\n10\n20\n20\n0\n10\n20\n20\n10\n10\n10\n20\n10\n97\n0\n75\n0\n76\n1\n\
             450\n1\n451\n0\n452\n0\n453\n2\n460\n{rad}\n461\n{shift}\n463\n0\n63\n5\n463\n1\n63\n3\n470\n{name}\n\
             0\nENDSEC\n0\nEOF\n"
        )
    };
    let (blue, green) = (aci_rgb(5), aci_rgb(3));
    for name in
        ["LINEAR", "INVLINEAR", "CYLINDER", "INVCYLINDER", "CURVED", "INVCURVED", "SPHERICAL", "INVSPHERICAL", "HEMISPHERICAL", "INVHEMISPHERICAL"]
    {
        let peak = if name.starts_with("INV") { blue } else { green };
        for centered in [true, false] {
            for deg in [0.0_f64, 45.0, 90.0, 135.0, 315.0] {
                let rad = deg.to_radians();
                let plain = read(dxf(1.0, name, rad, centered).as_bytes(), "p.dxf").unwrap();
                let want = {
                    let p = highlight(&plain, peak);
                    Vec2::new(-p.x, p.y)
                };
                let d = read(dxf(-1.0, name, rad, centered).as_bytes(), "g.dxf").unwrap();
                let b = d.extents(&Space::Model);
                assert!(b.min.x < 0.0 && b.max.x < 0.0, "boundary mirrored into -X: {b:?}");
                for (stage, doc) in [("read", d.clone()), ("save", roundtrip(&d))] {
                    let got = highlight(&doc, peak);
                    if name.ends_with("HEMISPHERICAL") && !centered {
                        let perp = Vec2::new(-rad.sin(), rad.cos());
                        let mperp = Vec2::new(-perp.x, perp.y);
                        assert!(
                            (got.dot(mperp) - want.dot(mperp)).abs() < 0.75,
                            "{name} centered=false at {deg}° on {stage}: got {got:?}, want edge of {want:?}"
                        );
                    } else {
                        assert!(got.dist(want) < 0.75, "{name} centered={centered} at {deg}° on {stage}: got {got:?}, want {want:?}");
                    }
                }
            }
        }
    }
    // Mixed-case off-centre spherical and inverted hemispherical names match too.
    for (name, centered, ocs_deg, want_deg) in
        [("invhemispherical", true, 45.0_f64, 315.0_f64), ("spherical", false, 315.0, 315.0), ("invspherical", false, 0.0, 270.0)]
    {
        let d = read(dxf(-1.0, name, ocs_deg.to_radians(), centered).as_bytes(), "g.dxf").unwrap();
        let h = first(&d, |k| if let EntityKind::Hatch(h) = k { Some(h.clone()) } else { None });
        let g = h.gradient.expect("gradient");
        let off = cadcraft_geom::norm_angle(g.angle - want_deg.to_radians() + std::f64::consts::PI) - std::f64::consts::PI;
        assert!(off.abs() < 1e-9, "{name}: got {}°, want {want_deg}°", g.angle.to_degrees());
    }
}

/// A TEXT in a tilted Z-up plane keeps its insertion point, alignment point and rotation in that
/// plane's OCS, so read as WCS ones it lands millions of units away in a drawing near UTM
/// coordinates and runs the wrong way — the read-side counterpart of #1886, which #2584 fixed for
/// HATCH and LWPOLYLINE and left TEXT for a follow-up.
#[test]
fn tilted_text_is_placed_as_seen_from_above() {
    // Extrusion (0.6,0,0.8): the OCS axes are x = (0,1,0) and y = (-0.8,0,0.6), so group 10
    // (2000,-800,600) is WCS (1000,2000,0), and a text with group 50 = 0 is drawn turned 90°.
    let text = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n2000\n20\n-800\n30\n600\n40\n2.5\n\
                1\nSURVEY\n210\n0.6\n220\n0\n230\n0.8\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    let tx = first(&d, |k| if let EntityKind::Text(t) = k { Some(t.clone()) } else { None });
    for (got, want) in [(tx.insert.x, 1000.0), (tx.insert.y, 2000.0), (tx.insert.z, 0.0)] {
        assert!((got - want).abs() < 1e-9, "insert {:?}", tx.insert);
    }
    assert!((tx.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{}", tx.rotation);
    // Its points are plan coordinates now, so the plane is spent rather than kept on the entity.
    assert_eq!(d.model.iter().next().unwrap().common.extrusion, Vec3::Z);
    // The text takes up its place in the drawing instead of an area millions of units across.
    let b = d.extents(&Space::Model);
    for (got, want) in [(b.min.x, 1000.0), (b.min.y, 2000.0)] {
        assert!((got - want).abs() < 10.0, "extents {b:?}");
    }
    // Saved flat in the WCS (no extrusion), it reads back in the same place.
    let b2 = roundtrip(&d).extents(&Space::Model);
    assert!((b2.min - b.min).len() < 1e-6 && (b2.max - b.max).len() < 1e-6, "{b2:?} vs {b:?}");

    // A plain text and one whose extrusion only carries noise are untouched.
    for ext in ["", "210\n0.0001\n220\n0\n230\n1\n"] {
        let plain = format!("0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n5\n20\n7\n40\n2.5\n1\nOK\n{ext}0\nENDSEC\n0\nEOF\n");
        let p = first(&read(plain.as_bytes(), "p.dxf").unwrap(), |k| if let EntityKind::Text(t) = k { Some(t.clone()) } else { None });
        assert_eq!((p.insert.x, p.insert.y, p.insert.z), (5.0, 7.0, 0.0), "{ext:?}");
        assert_eq!(p.rotation, 0.0, "{ext:?}");
    }
}

/// The two operations the plain fixture cannot reach: a nonzero turn (group 50) puts weight on the
/// plane's y axis in `plan_frame`, and a justified text carries an alignment point (group 11) that
/// has to be mapped with the insertion point. Numbers worked out by hand from the arbitrary axis
/// algorithm: extrusion (0.6,0,0.8) gives x = (0,1,0) and y = (-0.8,0,0.6), so a turn of 45° runs
/// along (−0.8,1)/√2 in plan, which is (−0.624695, 0.780869) normalized.
#[test]
fn tilted_text_turns_by_the_plane_axes_and_maps_its_alignment_point() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n2000\n20\n-800\n30\n600\n11\n2100\n21\n-800\n31\n600\n\
                40\n2.5\n50\n45\n72\n2\n73\n0\n1\nRIGHT\n210\n0.6\n220\n0\n230\n0.8\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "r.dxf").unwrap();
    let tx = first(&d, |k| if let EntityKind::Text(t) = k { Some(t.clone()) } else { None });
    // Both anchors go through the same frame: (2000,-800,600) → (1000,2000,0) and
    // (2100,-800,600) → (1000,2100,0).
    for (got, want) in [(tx.insert.x, 1000.0), (tx.insert.y, 2000.0), (tx.insert.z, 0.0)] {
        assert!((got - want).abs() < 1e-9, "insert {:?}", tx.insert);
    }
    let align = tx.align_pt.expect("a right-justified text keeps its alignment point");
    for (got, want) in [(align.x, 1000.0), (align.y, 2100.0), (align.z, 0.0)] {
        assert!((got - want).abs() < 1e-9, "align_pt {:?}", tx.align_pt);
    }
    // The direction is the plane's x axis turned by 45° in the plane, seen from above.
    let (want_x, want_y) = (-0.624695, 0.780869);
    assert!((tx.rotation.cos() - want_x).abs() < 1e-6, "cos {} (rotation {})", tx.rotation.cos(), tx.rotation);
    assert!((tx.rotation.sin() - want_y).abs() < 1e-6, "sin {} (rotation {})", tx.rotation.sin(), tx.rotation);
}

/// A mirrored plane (z < 0) maps its anchors once, in `text_from`'s mirror path. The tilted branch
/// must leave those points alone: mapping them again would move the text twice. The mirrored
/// tilted plane's footprint is otherwise unchanged from main and is a separate change.
#[test]
fn mirrored_tilted_text_anchors_are_mapped_once() {
    let raw = Vec3::new(2000.0, -800.0, 600.0);
    let n = Vec3::new(0.6, 0.0, -0.8);
    let text = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n2000\n20\n-800\n30\n600\n40\n2.5\n\
                1\nMIRROR\n210\n0.6\n220\n0\n230\n-0.8\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "m.dxf").unwrap();
    let tx = first(&d, |k| if let EntityKind::Text(t) = k { Some(t.clone()) } else { None });
    let once = cadcraft_geom::Mat4::ocs(n).apply(raw);
    let twice = cadcraft_geom::Mat4::ocs(n).apply(once);
    assert!((tx.insert - once).len() < 1e-9, "insert {:?}: wanted {once:?} (mapped once), not {twice:?} (twice)", tx.insert);
}

/// Issue #1886: a HATCH in a tilted plane (a terrain face) is drawn as seen from above, not turned
/// about the origin. With extrusion (0, 0.5, -√3/2) the OCS axes are x = (-1,0,0) and
/// y = (0, √3/2, 1/2): the square (1,0)..(3,2) lies over (-3,0)..(-1,√3), from z 0 up to z 1.
/// Before, the negative Z counted as a plain mirror and only x was flipped.
#[test]
fn tilted_hatch_is_drawn_as_seen_from_above() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n2\nSOLID\n70\n1\n71\n0\n91\n1\n\
                92\n2\n72\n0\n73\n1\n93\n4\n10\n1\n20\n0\n10\n3\n20\n0\n10\n3\n20\n2\n10\n1\n20\n2\n97\n0\n75\n0\n76\n1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "h.dxf").unwrap();
    let b = d.extents(&Space::Model);
    for (got, want) in [(b.min.x, -3.0), (b.min.y, 0.0), (b.max.x, -1.0), (b.max.y, 3f64.sqrt())] {
        assert!((got - want).abs() < 1e-9, "extents {b:?}");
    }
    let e = d.model.iter().next().unwrap();
    assert_eq!(e.common.extrusion, Vec3::Z, "its points are plan coordinates now");
    let EntityKind::Hatch(h) = &e.kind else { panic!("not a hatch") };
    assert!((h.elevation - 0.5).abs() < 1e-9, "the mean height of its corners: {}", h.elevation);
}

/// A tilted gradient hatch turns its gradient's direction with its boundary: in that plane OCS +X
/// is plan -X, so a gradient at 0 runs at 180°. A hemispherical one at 0 stays at 0, and an
/// off-centre spherical one projects its highlight side to the upper-right of the plan square.
#[test]
fn tilted_hatch_turns_its_gradient() {
    use cadcraft_color::{Rgb, aci_rgb};
    use cadcraft_render::{DisplayList, Kind, Options, build};
    use std::f64::consts::PI;
    let dxf = |nz: f64, ny: f64, name: &str, centered: bool| {
        let shift = if centered { 0 } else { 1 };
        format!(
            "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n{ny}\n230\n{nz}\n2\nSOLID\n70\n1\n71\n0\n91\n1\n\
                92\n2\n72\n0\n73\n1\n93\n4\n10\n1\n20\n0\n10\n3\n20\n0\n10\n3\n20\n2\n10\n1\n20\n2\n97\n0\n75\n0\n76\n1\n\
                450\n1\n451\n0\n452\n0\n453\n2\n460\n0\n461\n{shift}\n463\n0\n63\n5\n463\n1\n63\n3\n470\n{name}\n0\nENDSEC\n0\nEOF\n"
        )
    };
    for (name, want) in [("LINEAR", PI), ("HEMISPHERICAL", 0.0), ("INVHEMISPHERICAL", 0.0)] {
        let d = read(dxf(-0.8660254037844386, 0.5, name, true).as_bytes(), "h.dxf").unwrap();
        let h = first(&d, |k| if let EntityKind::Hatch(h) = k { Some(h.clone()) } else { None });
        let g = h.gradient.expect("a gradient");
        // The difference around the circle: just under 360° is as good as 0°.
        let off = cadcraft_geom::norm_angle(g.angle - want + PI) - PI;
        assert!(off.abs() < 1e-9, "{name}: gradient angle {}", g.angle);
    }
    let highlight = |d: &Drawing, peak: Rgb| {
        let l: DisplayList = build(d, &Space::Model, &Options::default());
        let dist = |x: Rgb| {
            (i32::from(x.0) - i32::from(peak.0)).abs() + (i32::from(x.1) - i32::from(peak.1)).abs() + (i32::from(x.2) - i32::from(peak.2)).abs()
        };
        let best = l.prims.iter().skip(1).filter(|p| p.kind == Kind::Tris).min_by_key(|p| dist(p.color)).expect("steps");
        let pts: Vec<Vec2> =
            l.prims.iter().filter(|p| p.kind == Kind::Tris && p.color == best.color).flat_map(|p| l.points(p).iter().copied()).collect();
        pts.iter().fold(Vec2::ZERO, |a, p| a + *p) * (1.0 / pts.len() as f64)
    };
    let (blue, green) = (aci_rgb(5), aci_rgb(3));
    // (0, 0.5, -√3/2) faces down and maps OCS (x, y) to plan (-x, √3/2 · y); (0, -√3/2, 0.5) faces
    // up and maps it to (x, 0.5 · y).
    let steep = 0.8660254037844386;
    for (nz, ny, sx, sy) in [(0.5, -steep, 1.0, 0.5), (-steep, 0.5, -1.0, steep)] {
        for (name, peak) in [("SPHERICAL", green), ("INVSPHERICAL", blue)] {
            let plain = read(dxf(1.0, 0.0, name, false).as_bytes(), "p.dxf").unwrap();
            let p = highlight(&plain, peak);
            let want = Vec2::new(sx * p.x, sy * p.y);
            let tilted = read(dxf(nz, ny, name, false).as_bytes(), "t.dxf").unwrap();
            let got = highlight(&tilted, peak);
            assert!(got.dist(want) < 0.05, "{name} off-centre, facing ({ny}, {nz}): got {got:?}, want {want:?}");
        }
    }
    // Reflect the same sloping plane across the Y axis. At a diagonal the
    // projection changes angles, but the two highlights must still mirror.
    for (name, peak) in [("SPHERICAL", green), ("INVSPHERICAL", blue)] {
        let centre = |nz, ny| {
            let input = dxf(nz, ny, name, false).replace("460\n0\n", &format!("460\n{}\n", PI / 4.0));
            highlight(&read(input.as_bytes(), "g.dxf").unwrap(), peak)
        };
        let up = centre(0.5, -steep);
        let down = centre(-0.5, steep);
        assert!(down.near(Vec2::new(-up.x, up.y), 0.05), "{name}: {up:?} vs {down:?}");
    }
}

/// A tilted polyline with a thickness, its normal pointing partly down Z, still extrudes toward -Z
/// once it is drawn as seen from above and saved with no normal.
#[test]
fn tilted_thick_polyline_keeps_its_extrusion_side() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n2\n70\n0\n39\n5\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n\
                10\n1\n20\n0\n10\n3\n20\n2\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let e = d.model.iter().next().unwrap();
    assert_eq!((e.common.thickness, e.common.extrusion), (-5.0, Vec3::Z));
    let back = roundtrip(&d);
    let e = back.model.iter().next().unwrap();
    assert_eq!((e.common.thickness, e.common.extrusion), (-5.0, Vec3::Z), "saved with no normal, it still extrudes toward -Z");
}

/// A straight tilted LWPOLYLINE keeps its vertex widths (groups 40/41) on the projected vertices.
#[test]
fn tilted_straight_lwpolyline_keeps_its_widths() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n2\n70\n0\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n\
                10\n1\n20\n0\n40\n0.5\n41\n1\n10\n3\n20\n2\n40\n1\n41\n0\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    let got: Vec<(f64, f64)> = p.vertices.iter().map(|v| (v.start_width, v.end_width)).collect();
    assert_eq!(got, vec![(0.5, 1.0), (1.0, 0.0)]);
    assert!((p.vertices[1].p.x + 3.0).abs() < 1e-9 && (p.vertices[1].p.y - 3f64.sqrt()).abs() < 1e-9, "{:?}", p.vertices[1].p);
}

/// A tilted LWPOLYLINE mixing straight and bulged edges keeps the widths of its straight edges;
/// only the points of the flattened arc have none.
#[test]
fn tilted_mixed_lwpolyline_keeps_its_straight_widths() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n3\n70\n0\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n\
                10\n0\n20\n0\n40\n0.5\n41\n1\n10\n2\n20\n0\n42\n1\n10\n4\n20\n0\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    let v = &p.vertices;
    assert!(v.len() > 4 && v.iter().all(|v| v.bulge == 0.0), "{} vertices", v.len());
    assert_eq!((v[0].start_width, v[0].end_width), (0.5, 1.0), "the straight edge keeps its widths");
    assert!(v[1..].iter().all(|v| v.start_width == 0.0 && v.end_width == 0.0), "the flattened arc has none");
    assert!((v[1].p.x + 2.0).abs() < 1e-9 && (v[v.len() - 1].p.x + 4.0).abs() < 1e-9, "{:?} {:?}", v[1].p, v[v.len() - 1].p);
}

/// A small arc next to a long straight edge stays an arc: its flattening tolerance comes from
/// its own size. The half circle of radius 1 bulges a whole unit off its chord.
#[test]
fn tilted_small_arc_beside_a_long_edge_stays_curved() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n3\n70\n0\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n\
                10\n0\n20\n0\n10\n10000\n20\n0\n42\n1\n10\n10002\n20\n0\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert!(p.vertices.len() > 8, "{} vertices", p.vertices.len());
    // OCS y maps to plan y times √3/2: the arc's far point is about 0.866 off the chord.
    let off = p.vertices.iter().map(|v| v.p.y.abs()).fold(0.0, f64::max);
    assert!((off - 3f64.sqrt() / 2.0).abs() < 1e-2, "the arc reaches {off} off its chord");
}

/// A tilted tapered arc spreads its width evenly over its flattened segments: from 1 at its
/// start to 3 at its end, each segment starting where the last one ended.
#[test]
fn tilted_tapered_arc_spreads_its_width() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n2\n70\n0\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n\
                10\n0\n20\n0\n40\n1\n41\n3\n42\n1\n10\n2\n20\n0\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    let v = &p.vertices;
    assert!(v.len() > 4, "{} vertices", v.len());
    let arc = &v[..v.len() - 1];
    assert_eq!(arc.first().map(|v| v.start_width), Some(1.0));
    assert!(arc.last().is_some_and(|v| (v.end_width - 3.0).abs() < 1e-9), "{:?}", arc.last());
    assert!(arc.windows(2).all(|w| (w[0].end_width - w[1].start_width).abs() < 1e-9 && w[0].start_width < w[1].start_width));
}

/// A tilted polyline made of a great many arcs is flattened within a budget: past a million
/// vertices its arcs stay chords, so a hostile file can't ask for gigabytes (#2584 review).
#[test]
fn a_tilted_polyline_of_many_arcs_is_flattened_within_a_budget() {
    let n = 50_000;
    let mut text = format!("0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n{n}\n70\n0\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n");
    for i in 0..n {
        text.push_str(&format!("10\n{i}\n20\n0\n42\n1\n"));
    }
    text.push_str("0\nENDSEC\n0\nEOF\n");
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    // Every arc flattened would be millions; the budget, one last arc past it and the chords.
    assert!(p.vertices.len() <= 1_000_000 + 4_096 + n, "{} vertices", p.vertices.len());
    assert!(p.vertices.len() > n, "the arcs before the budget are still curved");
}

/// Far from the origin even a tilt under a thousandth moves an object visibly, so it is
/// projected: with normal (0, 0.0009, 1) a polyline at elevation 1,000,000 lies about 900 units
/// up from its OCS y. Noise in a plan normal moves nothing visible and keeps the arcs.
#[test]
fn a_slight_tilt_far_away_is_projected_and_noise_is_not() {
    let poly = |n: &str, more: &str| {
        format!("0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n2\n70\n0\n38\n1000000\n{n}10\n0\n20\n0\n{more}10\n1\n20\n0\n0\nENDSEC\n0\nEOF\n")
    };
    let d = read(poly("210\n0\n220\n0.0009\n230\n1\n", "").as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    let ny = 0.0009 / (1.0f64 + 0.0009 * 0.0009).sqrt();
    assert!((p.vertices[0].p.y - ny * 1.0e6).abs() < 1e-6, "{:?}", p.vertices[0].p);
    assert_eq!(d.model.iter().next().unwrap().common.extrusion, Vec3::Z);
    let d = read(poly("210\n0\n220\n1e-15\n230\n1\n", "42\n1\n").as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert_eq!(p.vertices.iter().map(|v| v.bulge).collect::<Vec<_>>(), vec![1.0, 0.0], "a plan polyline keeps its arc");
}

/// Issue #1886: a LWPOLYLINE circle (two half-circle bulges) in the same tilted plane is the
/// ellipse it looks like from above, flattened; a plain one keeps its bulges.
#[test]
fn tilted_lwpolyline_is_drawn_as_seen_from_above() {
    let circle = |n: &str| {
        format!("0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n2\n70\n1\n{n}10\n1\n20\n0\n42\n1\n10\n-1\n20\n0\n42\n1\n0\nENDSEC\n0\nEOF\n")
    };
    let d = read(circle("210\n0\n220\n0.5\n230\n-0.8660254037844386\n").as_bytes(), "p.dxf").unwrap();
    let b = d.extents(&Space::Model);
    let ry = 3f64.sqrt() / 2.0;
    for (got, want) in [(b.min.x, -1.0), (b.min.y, -ry), (b.max.x, 1.0), (b.max.y, ry)] {
        assert!((got - want).abs() < 5e-3, "extents {b:?}");
    }
    let e = d.model.iter().next().unwrap();
    assert_eq!(e.common.extrusion, Vec3::Z);
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert!(p.vertices.len() > 8 && p.vertices.iter().all(|v| v.bulge == 0.0), "{} vertices", p.vertices.len());
    let plain = read(circle("").as_bytes(), "p.dxf").unwrap();
    let p = first(&plain, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert_eq!(p.vertices.iter().map(|v| v.bulge).collect::<Vec<_>>(), vec![1.0, 1.0]);
}

/// A 2D POLYLINE (heavy polyline) in a tilted plane is drawn as seen from above, like a
/// LWPOLYLINE: before, its OCS points were taken for world coordinates. With extrusion
/// (0, 0.5, -√3/2) the OCS axes are x = (-1,0,0) and y = (0, √3/2, 1/2), and the elevation of 2
/// moves the plane by twice the normal, (0, 1, -√3): the square (1,0)..(3,2) lies over
/// (-3,1)..(-1,1+√3), its corners at a mean height of 1/2 - √3.
#[test]
fn tilted_2d_polyline_is_drawn_as_seen_from_above() {
    let square = |n: &str| {
        format!(
            "0\nSECTION\n2\nENTITIES\n0\nPOLYLINE\n8\n0\n66\n1\n10\n0\n20\n0\n30\n2\n70\n1\n{n}\
             0\nVERTEX\n8\n0\n10\n1\n20\n0\n0\nVERTEX\n8\n0\n10\n3\n20\n0\n0\nVERTEX\n8\n0\n10\n3\n20\n2\n\
             0\nVERTEX\n8\n0\n10\n1\n20\n2\n0\nSEQEND\n0\nENDSEC\n0\nEOF\n"
        )
    };
    let d = read(square("210\n0\n220\n0.5\n230\n-0.8660254037844386\n").as_bytes(), "p.dxf").unwrap();
    let b = d.extents(&Space::Model);
    let r3 = 3f64.sqrt();
    for (got, want) in [(b.min.x, -3.0), (b.min.y, 1.0), (b.max.x, -1.0), (b.max.y, 1.0 + r3)] {
        assert!((got - want).abs() < 1e-9, "extents {b:?}");
    }
    let e = d.model.iter().next().unwrap();
    assert_eq!(e.common.extrusion, Vec3::Z, "its points are plan coordinates now");
    let EntityKind::LwPolyline(p) = &e.kind else { panic!("not a polyline") };
    assert!((p.elevation - (0.5 - r3)).abs() < 1e-9, "the mean height of its corners: {}", p.elevation);
    // In plan and in the mirrored plane the polyline stays as it was: mirrored only in x.
    let plain = read(square("").as_bytes(), "p.dxf").unwrap();
    let b = plain.extents(&Space::Model);
    assert!((b.min.x - 1.0).abs() < 1e-9 && (b.max.y - 2.0).abs() < 1e-9, "extents {b:?}");
    let mirrored = read(square("210\n0\n220\n0\n230\n-1\n").as_bytes(), "p.dxf").unwrap();
    let b = mirrored.extents(&Space::Model);
    assert!((b.min.x + 3.0).abs() < 1e-9 && (b.max.x + 1.0).abs() < 1e-9, "extents {b:?}");
    assert_eq!(mirrored.model.iter().next().unwrap().common.extrusion, Vec3::new(0.0, 0.0, -1.0));
}

/// A tilted 2D POLYLINE with an arc keeps its shape as seen from above: the half circle from
/// (0,0) to (2,0) is flattened into its half ellipse, in plan x from -2 to 0 and reaching √3/2.
#[test]
fn tilted_2d_polyline_arc_is_flattened() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nPOLYLINE\n8\n0\n66\n1\n10\n0\n20\n0\n30\n0\n70\n0\n210\n0\n220\n0.5\n230\n-0.8660254037844386\n\
                0\nVERTEX\n8\n0\n10\n0\n20\n0\n42\n1\n0\nVERTEX\n8\n0\n10\n2\n20\n0\n0\nSEQEND\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "p.dxf").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert!(p.vertices.len() > 8 && p.vertices.iter().all(|v| v.bulge == 0.0), "{} vertices", p.vertices.len());
    let b = d.extents(&Space::Model);
    // Bulge 1 turns counter-clockwise from (0,0) to (2,0), so the arc runs below its chord, down
    // to OCS y -1: plan y -√3/2.
    for (got, want) in [(b.min.x, -2.0), (b.max.x, 0.0), (b.min.y, -(3f64.sqrt()) / 2.0), (b.max.y, 0.0)] {
        assert!((got - want).abs() < 5e-3, "extents {b:?}");
    }
}

/// The model extents of a one-loop solid HATCH whose edge boundary is `edges` (group 72 onwards).
fn hatch_edge_extents(edges: &str) -> Bounds2 {
    let n = edges.matches("72\n").count();
    let text = format!(
        "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n\
         91\n1\n92\n1\n93\n{n}\n{edges}97\n0\n75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n"
    );
    read(text.as_bytes(), "h.dxf").unwrap().extents(&Space::Model)
}

/// Issues #492, #493, #494: a full-circle arc edge, spline edges (knots come before the control
/// points) and clockwise ellipse edges all keep their curve.
#[test]
fn hatch_edges_keep_full_circles_splines_and_clockwise_ellipses() {
    let near = |b: Bounds2, want: [f64; 4]| {
        let got = [b.min.x, b.min.y, b.max.x, b.max.y];
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3), "extents {got:?}, want {want:?}");
    };
    // #492: one arc edge from 0 to 360.
    near(hatch_edge_extents("72\n2\n10\n0\n20\n0\n40\n5\n50\n0\n51\n360\n73\n1\n"), [-5.0, -5.0, 5.0, 5.0]);
    // #493: a cubic Bezier through (0,0)..(4,0) peaking at y = 3, closed by a line.
    let spline = "72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n\
                  10\n0\n20\n0\n10\n0\n20\n4\n10\n4\n20\n4\n10\n4\n20\n0\n97\n0\n";
    near(hatch_edge_extents(&format!("{spline}72\n1\n10\n4\n20\n0\n11\n0\n21\n0\n")), [0.0, 0.0, 4.0, 3.0]);
    // #494: the clockwise half-ellipse from 0 to 180 is the lower half, closed by its diameter.
    let ellipse = |ccw| format!("72\n3\n10\n0\n20\n0\n11\n5\n21\n0\n40\n0.5\n50\n0\n51\n180\n73\n{ccw}\n72\n1\n10\n-5\n20\n0\n11\n5\n21\n0\n");
    near(hatch_edge_extents(&ellipse(0)), [-5.0, -2.5, 5.0, 0.0]);
    near(hatch_edge_extents(&ellipse(1)), [-5.0, 0.0, 5.0, 2.5]);
}

/// A solid HATCH loop flagged as not closed (92 bit 32), here three lines that don't meet, isn't
/// filled: joined into one polygon it filled a wedge between the lines. The closed loop stays.
#[test]
fn hatch_loop_flagged_not_closed_is_not_filled() {
    let line = |x0: f64, y0: f64, x1: f64, y1: f64| format!("72\n1\n10\n{x0}\n20\n{y0}\n11\n{x1}\n21\n{y1}\n");
    let square = [line(0.0, 0.0, 1.0, 0.0), line(1.0, 0.0, 1.0, 1.0), line(1.0, 1.0, 0.0, 1.0), line(0.0, 1.0, 0.0, 0.0)].concat();
    let open = [line(10.0, 0.0, 10.0, 50.0), line(40.0, 30.0, 40.0, 20.0), line(30.0, 40.0, 30.0, 10.0)].concat();
    let text = format!(
        "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n\
         91\n2\n92\n1\n93\n4\n{square}97\n0\n92\n33\n93\n3\n{open}97\n0\n75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n"
    );
    let d = read(text.as_bytes(), "h.dxf").unwrap();
    let h = hatches(&d);
    assert_eq!(h[0].loops.len(), 1, "only the closed loop is kept");
    let b = d.extents(&Space::Model);
    assert!(b.max.x <= 1.0 + 1e-9 && b.max.y <= 1.0 + 1e-9, "extents {b:?}");
}

/// Issue #923: a HATCH spline edge caps its degree at 10 like the SPLINE reader does, both when the
/// knots are valid for the stated degree and when the reader falls back to the control polygon.
#[test]
fn hatch_spline_edge_caps_degree_like_spline() {
    let control: Vec<Vec2> = (0..13).map(|i| Vec2::new(f64::from(i), f64::from(i % 2) * 10.0)).collect();
    let points: String = control.iter().map(|c| format!("10\n{}\n20\n{}\n", c.x, c.y)).collect();
    let close = "72\n1\n10\n12\n20\n0\n11\n0\n21\n0\n";
    // The degree-10 curve over the same controls, which is what the capped edge must produce.
    let want = cadcraft_geom::Spline::from_control(control, 10).tessellate(1e-3);
    let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    for p in &want {
        (lo, hi) = (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)));
    }
    // Degree 12 with 13 controls: a valid knot vector has 26 knots; the second edge gives none.
    let knots = format!("{}{}", "40\n0\n".repeat(13), "40\n1\n".repeat(13));
    for (nk, knots) in [(26, knots.as_str()), (0, "")] {
        let edge = format!("72\n4\n94\n12\n73\n0\n74\n0\n95\n{nk}\n96\n13\n{knots}{points}97\n0\n{close}");
        let b = hatch_edge_extents(&edge);
        for (got, want) in [(b.min.x, lo.x), (b.min.y, lo.y), (b.max.x, hi.x), (b.max.y, hi.y)] {
            assert!((got - want).abs() < 1e-6, "extents {b:?}, want {lo:?} {hi:?} (knots {nk})");
        }
    }
}

#[test]
fn mirrored_text_extrusion_keeps_its_footprint() {
    // TEXT at OCS (-10,5) under extrusion (0,0,-1) starts at WCS (10,5) and runs towards -x (with
    // mirrored glyphs). Drawn readable, it becomes right-justified at (10,5) with the same footprint.
    let text = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n-10\n20\n5\n40\n1\n1\nAB\n210\n0\n220\n0\n230\n-1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    let t = first(&d, |k| if let EntityKind::Text(t) = k { Some(t.clone()) } else { None });
    assert_eq!(t.halign, HAlign::Right);
    assert!(t.rotation.abs() < 1e-12, "{}", t.rotation);
    let a = t.align_pt.expect("right-justified text has an alignment point");
    assert!((a.x - 10.0).abs() < 1e-9 && (a.y - 5.0).abs() < 1e-9, "{a:?}");
    let list = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
    // ('B' ends a tenth short of its advance at this height.)
    let right = list.bounds.max.x;
    assert!(right <= 10.0 + 1e-9 && right > 9.9 - 1e-9 && list.bounds.min.x < 9.5, "drawn left of (10,5): {:?}", list.bounds);
    // The same footprint as the text written right-justified at (10,5) in the first place.
    let plain = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n0\n20\n5\n40\n1\n1\nAB\n72\n2\n11\n10\n21\n5\n0\nENDSEC\n0\nEOF\n";
    let plain = cadcraft_render::build(&read(plain.as_bytes(), "p.dxf").unwrap(), &Space::Model, &cadcraft_render::Options::default());
    assert!(list.bounds.min.dist(plain.bounds.min) < 1e-9 && list.bounds.max.dist(plain.bounds.max) < 1e-9, "{:?} {:?}", list.bounds, plain.bounds);
}

#[test]
fn mirrored_mtext_extrusion_keeps_its_footprint() {
    // MTEXT at (0,0) with direction (1,0), top-left attachment and extrusion (0,0,-1): the line height
    // runs along extrusion × direction = (0,-1), so the text box lies above the insertion point
    // (glyphs upside down). Drawn readable: turned round, top-right attachment, same box.
    let text =
        "0\nSECTION\n2\nENTITIES\n0\nMTEXT\n8\n0\n10\n0\n20\n0\n40\n1\n71\n1\n1\nAB\n11\n1\n21\n0\n210\n0\n220\n0\n230\n-1\n0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "mt.dxf").unwrap();
    let t = first(&d, |k| if let EntityKind::MText(t) = k { Some(t.clone()) } else { None });
    assert_eq!(t.attach, 3);
    assert!((t.rotation - std::f64::consts::PI).abs() < 1e-12, "{}", t.rotation);
    let b = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default()).bounds;
    assert!(b.min.x > -0.2 && b.max.x > 0.5 && b.min.y > -0.2 && b.max.y > 0.5, "box right of and above (0,0): {b:?}");
}

/// Attributes in the plane of extrusion `n` (#3541): the DXF of block BL holding two ATTDEFs that
/// start at world point `start` and turn `degrees` in that plane (LEFT, and RIGHT, right-justified,
/// whose baseline ends 20 units on), a reference to BL at the origin whose two ATTRIBs repeat
/// them, and a 100 × 60 rectangle round `start`. Groups 10 and 11 hold OCS coordinates (DXF
/// Reference, ATTDEF and ATTRIB), worked out here with the arbitrary axis algorithm. Also returns
/// the world end of RIGHT's baseline and the world direction the attributes run in.
fn tilted_attribute_dxf(n: Vec3, start: Vec3, degrees: f64) -> (String, Vec3, Vec3) {
    // Ax = Wy × N when N is near the Z axis (|Nx| and |Ny| under 1/64), else Wz × N; Ay = N × Ax.
    let n = n.normalized();
    let near_z = n.x.abs() < 1.0 / 64.0 && n.y.abs() < 1.0 / 64.0;
    let ax = if near_z { Vec3::new(0.0, 1.0, 0.0) } else { Vec3::Z }.cross(n).normalized();
    let ay = n.cross(ax).normalized();
    let pt = |code: i32, p: Vec3| format!("{code}\n{}\n{}\n{}\n{}\n{}\n", p.dot(ax), code + 10, p.dot(ay), code + 20, p.dot(n));
    let turn = degrees.to_radians();
    let dir = ax * turn.cos() + ay * turn.sin();
    let end = start + dir * 20.0;
    let attribute = |kind: &str, tag: &str| {
        let right = if tag == "RIGHT" { format!("72\n2\n{}", pt(11, end)) } else { String::new() };
        let prompt = if kind == "ATTDEF" { "3\nValue\n" } else { "" };
        format!(
            "0\n{kind}\n8\n0\n{}40\n3\n1\n{tag}\n50\n{degrees}\n210\n{}\n220\n{}\n230\n{}\n{prompt}2\n{tag}\n70\n0\n{right}",
            pt(10, start),
            n.x,
            n.y,
            n.z
        )
    };
    let (x0, y0, x1, y1) = (start.x - 50.0, start.y - 30.0, start.x + 50.0, start.y + 30.0);
    let text = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBL\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBL\n{}{}0\nENDBLK\n8\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n4\n70\n1\n10\n{x0}\n20\n{y0}\n10\n{x1}\n20\n{y0}\n10\n{x1}\n20\n{y1}\n10\n{x0}\n20\n{y1}\n\
         0\nINSERT\n8\n0\n66\n1\n2\nBL\n10\n0\n20\n0\n30\n0\n{}{}0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n",
        attribute("ATTDEF", "LEFT"),
        attribute("ATTDEF", "RIGHT"),
        attribute("ATTRIB", "LEFT"),
        attribute("ATTRIB", "RIGHT"),
    );
    (text, end, dir)
}

/// The ATTDEFs of block BL (with their extrusions) and the ATTRIBs of the first block reference.
fn attributes(d: &Drawing) -> (Vec<(Attrib, Vec3)>, Vec<Attrib>) {
    let defs = d.block("BL").expect("block BL").entities.iter();
    let defs = defs.filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some((a.clone(), e.common.extrusion)) } else { None });
    let refs = first(d, |k| if let EntityKind::Insert(i) = k { Some(i.attribs.clone()) } else { None });
    (defs.collect(), refs)
}

/// Issue #3541: an ATTDEF and an ATTRIB in a tilted plane near survey coordinates are read at their
/// world points, turned the way the plane runs in plan, and drawn there, not millions of units
/// away at their OCS coordinates read as world ones.
#[test]
fn tilted_attributes_are_read_at_their_world_points() {
    let start = Vec3::new(550_050.0, 9_580_030.0, 0.0);
    let (text, end, dir) = tilted_attribute_dxf(Vec3::new(0.3, -0.2, 0.93), start, 30.0);
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    let plan = dir.xy().normalized();
    let check = |a: &Attrib, what: &str| {
        assert!((a.text.insert - start).len() < 1e-6, "{what} {} insert {:?}", a.tag, a.text.insert);
        if a.tag == "RIGHT" {
            let at = a.text.align_pt.expect("a right-justified attribute keeps its alignment point");
            assert!((at - end).len() < 1e-6, "{what} RIGHT alignment point {at:?}, want {end:?}");
        }
        let runs = Vec2::new(a.text.rotation.cos(), a.text.rotation.sin());
        assert!((runs - plan).len() < 1e-9, "{what} {} runs along {runs:?}, want {plan:?}", a.tag);
    };
    let (defs, refs) = attributes(&d);
    assert_eq!((defs.len(), refs.len()), (2, 2));
    for (a, extrusion) in &defs {
        check(a, "ATTDEF");
        // Its points are plan coordinates now, so the plane they were in is spent.
        assert_eq!(*extrusion, Vec3::Z, "ATTDEF {}", a.tag);
    }
    for a in &refs {
        check(a, "ATTRIB");
    }
    // The ATTRIBs are drawn inside the rectangle's neighbourhood.
    let b = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default()).bounds;
    assert!(b.min.x > start.x - 80.0 && b.max.x < start.x + 80.0 && b.min.y > start.y - 60.0 && b.max.y < start.y + 60.0, "drawn over {b:?}");

    // In a plane standing on edge (normal along X) a direction turned -90° runs straight down and
    // leaves no direction in plan: the attributes keep the file's turn, at their world points.
    let (text, _, _) = tilted_attribute_dxf(Vec3::new(1.0, 0.0, 0.0), start, -90.0);
    let d = read(text.as_bytes(), "edge.dxf").unwrap();
    let (defs, refs) = attributes(&d);
    for a in defs.iter().map(|(a, _)| a).chain(&refs) {
        assert!((a.text.insert - start).len() < 1e-6, "{} insert {:?}", a.tag, a.text.insert);
        assert!((a.text.rotation - (-90f64).to_radians()).abs() < 1e-12, "{} rotation {}", a.tag, a.text.rotation);
    }
}

/// Issue #3541, on save: tilted attributes are written at their world points with no plane
/// (groups 10 and 11 in the WCS, no 210), and reopened where they were read.
#[test]
fn tilted_attributes_are_saved_at_their_world_points_and_reopened_there() {
    let start = Vec3::new(550_050.0, 9_580_030.0, 0.0);
    let (text, end, _) = tilted_attribute_dxf(Vec3::new(0.3, -0.2, 0.93), start, 30.0);
    let d = read(text.as_bytes(), "a.dxf").unwrap();
    let out = write_dxf(&d);
    let pairs = dxf_pairs(&out);
    for kind in ["ATTDEF", "ATTRIB"] {
        let recs = dxf_records(&pairs, kind);
        assert_eq!(recs.len(), 2, "{kind}");
        for r in recs {
            let num = |code: i32, default: f64| group(r, &code.to_string()).map_or(default, |v| v.parse::<f64>().unwrap());
            let point = |code: i32, default_z: f64| Vec3::new(num(code, 0.0), num(code + 10, 0.0), num(code + 20, default_z));
            let tag = group(r, "2").unwrap_or_default();
            assert_eq!(point(210, 1.0), Vec3::Z, "{kind} {tag} is written with a plane");
            let (code, want) = if tag == "RIGHT" { (11, end) } else { (10, start) };
            assert!((point(code, 0.0) - want).len() < 1e-6, "{kind} {tag} group {code}: {:?}, want {want:?}", point(code, 0.0));
        }
    }
    let back = read_dxf(out.as_bytes()).unwrap();
    let ((defs, refs), (defs2, refs2)) = (attributes(&d), attributes(&back));
    let same = |a: &Attrib, b: &Attrib| {
        assert_eq!(a.tag, b.tag);
        // A justified attribute is placed by its alignment point: the writer derives its group 10
        // from it (#1050), so only a baseline-left one keeps its own.
        if a.text.align_pt.is_none() {
            assert!((a.text.insert - b.text.insert).len() < 1e-6, "{} insert {:?} came back as {:?}", a.tag, a.text.insert, b.text.insert);
        }
        assert!(a.text.align_pt.zip(b.text.align_pt).is_none_or(|(p, q)| (p - q).len() < 1e-6), "{} alignment point", a.tag);
        assert_eq!(a.text.align_pt.is_some(), b.text.align_pt.is_some(), "{} alignment point", a.tag);
        assert!((a.text.rotation - b.text.rotation).abs() < 1e-9, "{} rotation {} came back as {}", a.tag, a.text.rotation, b.text.rotation);
    };
    assert_eq!((defs2.len(), refs2.len()), (2, 2));
    for ((a, _), (b, extrusion)) in defs.iter().zip(&defs2) {
        same(a, b);
        assert_eq!(*extrusion, Vec3::Z, "ATTDEF {}", b.tag);
    }
    for (a, b) in refs.iter().zip(&refs2) {
        same(a, b);
    }
}

/// A block reference in a tilted plane is still read as is (its block drawn at the OCS point read),
/// so the ATTRIBs in that plane stay as read too, on the block's own ATTDEFs, rather than mapped
/// away from the block.
#[test]
fn attributes_of_a_tilted_reference_stay_with_its_block() {
    let start = Vec3::new(50.0, 30.0, 0.0);
    let (flat, _, _) = tilted_attribute_dxf(Vec3::Z, start, 30.0);
    let (blocks, reference) = flat.split_once("0\nINSERT\n").unwrap();
    let plane = "210\n0.3\n220\n-0.2\n230\n0.93\n";
    let flat_plane = "210\n0\n220\n0\n230\n1\n";
    assert_eq!(reference.matches(flat_plane).count(), 2);
    let text = format!("{blocks}0\nINSERT\n{plane}{}", reference.replace(flat_plane, plane));
    let d = read(text.as_bytes(), "r.dxf").unwrap();
    let (defs, refs) = attributes(&d);
    assert_eq!(refs.len(), 2);
    for a in &refs {
        let def = defs.iter().find(|(def, _)| def.tag == a.tag).expect("its definition");
        assert_eq!(a.text.insert, def.0.text.insert, "{} left its definition", a.tag);
    }
}

/// Attributes on the Z axis are read exactly as written, and saved so; a plane facing down keeps
/// the mirrored reading, which maps its points once (#3541 changes neither).
#[test]
fn flat_and_mirrored_attributes_read_as_before() {
    let start = Vec3::new(550_050.125, 9_580_030.375, 12.5);
    // A turn of -30° stays -30° (taken through the plane it would come back as 330°).
    let (text, _, _) = tilted_attribute_dxf(Vec3::Z, start, -30.0);
    let d = read(text.as_bytes(), "flat.dxf").unwrap();
    let (defs, refs) = attributes(&d);
    for a in defs.iter().map(|(a, _)| a).chain(&refs) {
        assert_eq!((a.text.insert, a.text.rotation), (start, (-30f64).to_radians()), "{}", a.tag);
    }
    let out = write_dxf(&d);
    let pairs = dxf_pairs(&out);
    for r in dxf_records(&pairs, "ATTDEF").into_iter().chain(dxf_records(&pairs, "ATTRIB")).filter(|r| group(r, "2") == Some("LEFT")) {
        let num = |code: &str| group(r, code).map(|v| v.parse::<f64>().unwrap());
        assert_eq!((num("10"), num("20"), num("30"), num("210")), (Some(start.x), Some(start.y), Some(start.z), None));
    }
    // Facing down and tilted: the mirrored reading maps the start point once, to `start`.
    let (text, _, _) = tilted_attribute_dxf(Vec3::new(0.6, 0.0, -0.8), start, 30.0);
    let d = read(text.as_bytes(), "down.dxf").unwrap();
    let (defs, refs) = attributes(&d);
    for a in defs.iter().map(|(a, _)| a).chain(&refs).filter(|a| a.tag == "LEFT") {
        assert!((a.text.insert - start).len() < 1e-6, "{} insert {:?}, want {start:?}", a.tag, a.text.insert);
    }
}

// --- SVG import ---

/// One 20mm×10mm page whose user units are millimetres; the reader flips Y, so a point at
/// SVG y lands at `10 - y` in the drawing.
const SVG_PAGE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10">"#;

fn kinds(d: &Drawing) -> Vec<&'static str> {
    d.model.iter().map(|e| e.kind.type_name()).collect()
}

fn gzip_of(data: &[u8]) -> Vec<u8> {
    let mut crc: u32 = 0xffff_ffff;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320u32 & 0u32.wrapping_sub(crc & 1));
        }
    }
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
    out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(data, 6));
    out.extend_from_slice(&(!crc).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

#[test]
fn svg_shapes_become_entities_in_millimetres() {
    let svg = format!(
        "{SVG_PAGE}<rect x=\"1\" y=\"1\" width=\"4\" height=\"3\"/><circle cx=\"10\" cy=\"5\" r=\"2\"/>\
         <ellipse cx=\"10\" cy=\"5\" rx=\"4\" ry=\"2\"/><line x1=\"0\" y1=\"0\" x2=\"20\" y2=\"10\"/>\
         <polyline points=\"0,0 5,0 5,5\"/><polygon points=\"0,0 2,0 1,1\"/></svg>"
    );
    let d = read(svg.as_bytes(), "shapes.svg").unwrap();
    assert_eq!(kinds(&d), ["Polyline", "Circle", "Ellipse", "Line", "Polyline", "Polyline"]);
    let r = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert!(r.closed);
    let got: Vec<Vec2> = r.vertices.iter().map(|v| v.p).collect();
    let want = [Vec2::new(1.0, 9.0), Vec2::new(5.0, 9.0), Vec2::new(5.0, 6.0), Vec2::new(1.0, 6.0)];
    for (g, w) in got.iter().zip(want.iter()) {
        assert!((*g - *w).len() < 1e-9, "{g:?} vs {w:?}");
    }
    let c = first(&d, |k| if let EntityKind::Circle(c) = k { Some(c.clone()) } else { None });
    assert!((c.radius - 2.0).abs() < 1e-9 && (c.center.x - 10.0).abs() < 1e-9 && (c.center.y - 5.0).abs() < 1e-9, "{c:?}");
    let e = first(&d, |k| if let EntityKind::Ellipse(e) = k { Some(e.clone()) } else { None });
    let major = Vec2::new(e.major.x, e.major.y);
    assert!((major.len() - 4.0).abs() < 1e-9 && (e.ratio - 0.5).abs() < 1e-9, "{e:?}");
    let l = first(&d, |k| if let EntityKind::Line(l) = k { Some(l.clone()) } else { None });
    assert!((l.a.y - 10.0).abs() < 1e-9 && (l.b.y).abs() < 1e-9, "{l:?}");
}

#[test]
fn svg_ellipse_major_axis_is_relative_to_its_centre() {
    // Away from the origin: the major axis was stored as the absolute point centre + axis.
    let svg = format!("{SVG_PAGE}<ellipse cx=\"15\" cy=\"2\" rx=\"2\" ry=\"1\"/><circle cx=\"15\" cy=\"2\" r=\"1\"/></svg>");
    let d = read(svg.as_bytes(), "ellipse.svg").unwrap();
    assert_eq!(kinds(&d), ["Ellipse", "Circle"]);
    let e = first(&d, |k| if let EntityKind::Ellipse(e) = k { Some(e.clone()) } else { None });
    assert!((e.center - Vec3::new(15.0, 8.0, 0.0)).len() < 1e-9, "{e:?}");
    assert!((e.major.x.abs() - 2.0).abs() < 1e-9 && e.major.y.abs() < 1e-9 && e.major.z == 0.0, "{e:?}");
    assert!((e.ratio - 0.5).abs() < 1e-9, "{e:?}");
    let c = first(&d, |k| if let EntityKind::Circle(c) = k { Some(c.clone()) } else { None });
    assert!((c.center - Vec3::new(15.0, 8.0, 0.0)).len() < 1e-9 && (c.radius - 1.0).abs() < 1e-9, "{c:?}");
}

#[test]
fn svg_rotated_ellipse_keeps_its_turn() {
    // The page maps SVG (x, y) to (x, 10 - y); undo that, then rotate by -30°, to get back to the ellipse's own frame.
    let svg = format!("{SVG_PAGE}<ellipse cx=\"0\" cy=\"0\" rx=\"20\" ry=\"10\" transform=\"rotate(30)\"/></svg>");
    let d = read(svg.as_bytes(), "rotated.svg").unwrap();
    assert_eq!(kinds(&d), ["Ellipse"]);
    let e = first(&d, |k| if let EntityKind::Ellipse(e) = k { Some(e.clone()) } else { None });
    let major = Vec2::new(e.major.x, e.major.y);
    assert!((major.len() - 20.0).abs() < 1e-9 && (e.ratio - 0.5).abs() < 1e-9, "{e:?}");
    let (s, c) = 30f64.to_radians().sin_cos();
    let want = Vec2::new(20.0 * c, -20.0 * s);
    assert!((major - want).len() < 1e-9 || (major + want).len() < 1e-9, "{e:?}");
    let (ux, uy) = (e.center.x + major.x, 10.0 - (e.center.y + major.y));
    let (x, y) = (c * ux + s * uy, -s * ux + c * uy);
    assert!(((x / 20.0).powi(2) + (y / 10.0).powi(2) - 1.0).abs() < 1e-9, "{e:?}");
}

#[test]
fn svg_sheared_circle_has_the_axes_of_its_image() {
    // matrix(1 0 1 1 0 0) is B = [[1, 1], [0, 1]]; the page then flips Y at one millimetre per unit.
    let svg = format!("{SVG_PAGE}<circle r=\"1\" transform=\"matrix(1 0 1 1 0 0)\"/></svg>");
    let d = read(svg.as_bytes(), "sheared.svg").unwrap();
    assert_eq!(kinds(&d), ["Ellipse"]);
    let e = first(&d, |k| if let EntityKind::Ellipse(e) = k { Some(e.clone()) } else { None });
    let major = Vec2::new(e.major.x, e.major.y);
    let s_max = ((3.0 + 5f64.sqrt()) / 2.0).sqrt();
    let s_min = ((3.0 - 5f64.sqrt()) / 2.0).sqrt();
    assert!((major.len() - s_max).abs() < 1e-9 * s_max, "{e:?}");
    assert!((e.ratio - s_min / s_max).abs() < 1e-9, "{e:?}");
    let (ux, uy) = (major.x, -major.y);
    let pre = Vec2::new(ux - uy, uy);
    assert!((pre.len() - 1.0).abs() < 1e-9, "B⁻¹·major = {pre:?}, {e:?}");
    assert!(major.x.abs() > 1e-3 && major.y.abs() > 1e-3, "{e:?}");
}

#[test]
fn svg_tiny_sheared_circle_has_the_axes_of_its_image() {
    // Columns (1, 0.5)·1e-6 and (1, -0.5)·1e-6: far from orthogonal, though their dot product is tiny.
    let svg = format!("{SVG_PAGE}<circle r=\"1\" transform=\"matrix(1e-6 0.5e-6 1e-6 -0.5e-6 0 0)\"/></svg>");
    let d = read(svg.as_bytes(), "tiny.svg").unwrap();
    assert_eq!(kinds(&d), ["Ellipse"]);
    let e = first(&d, |k| if let EntityKind::Ellipse(e) = k { Some(e.clone()) } else { None });
    let major = Vec2::new(e.major.x, e.major.y);
    assert!(major.y.abs() <= 1e-9 * major.x.abs(), "{e:?}");
    let want = 2f64.sqrt() * 1e-6;
    assert!((major.len() - want).abs() < 1e-9 * want, "{e:?}");
    assert!((e.ratio - 0.5).abs() < 1e-9, "{e:?}");
}

#[test]
fn svg_path_lines_curves_and_arcs() {
    let svg = format!("{SVG_PAGE}<path d=\"M1 1 L5 1 C6 1 7 2 8 3\"/><path d=\"M0 0 A5 5 0 0 1 10 0 Z\"/></svg>");
    let d = read(svg.as_bytes(), "paths.svg").unwrap();
    assert_eq!(kinds(&d), ["Polyline", "Spline", "Polyline"]);
    let line_run = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert!(!line_run.closed && line_run.vertices.len() == 2, "{line_run:?}");
    let spline = first(&d, |k| if let EntityKind::Spline(s) = k { Some(s.clone()) } else { None });
    assert!(spline.is_valid(), "{spline:?}");
    let arc = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::LwPolyline(p) if p.vertices.first().is_some_and(|v| v.bulge != 0.0) => Some(p.clone()),
            _ => None,
        })
        .expect("an arc becomes a bulge vertex");
    assert!(arc.closed && arc.vertices.len() == 2, "{arc:?}");
    let bulge = arc.vertices[0].bulge;
    assert!((bulge.abs() - 1.0).abs() < 1e-6, "semicircle bulge is ±1, got {bulge}");
}

#[test]
fn svg_elliptical_arc_is_flattened_and_reaches_its_end() {
    // Unequal radii must not collapse into a circular bulge: the end must still be reached.
    let svg = format!("{SVG_PAGE}<path d=\"M2 5 A4 2 0 0 1 10 5\"/></svg>");
    let d = read(svg.as_bytes(), "a.svg").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert!(p.vertices.len() > 2 && p.vertices.iter().all(|v| v.bulge == 0.0), "{p:?}");
    let top = p.vertices.iter().map(|v| v.p.y).fold(f64::MIN, f64::max);
    assert!((top - 7.0).abs() < 0.1, "half ellipse rises by ry, got {top}");

    // Radii too small for the chord are scaled up, so the flattened arc still ends at the endpoint.
    let svg = format!("{SVG_PAGE}<path d=\"M2 5 A1 1 0 0 1 10 5\"/><path d=\"M2 5 A1 0.5 0 0 1 10 5\"/></svg>");
    let d = read(svg.as_bytes(), "s.svg").unwrap();
    let end = Vec2::new(10.0, 5.0);
    let mut seen = 0;
    for e in d.model.iter() {
        if let EntityKind::LwPolyline(p) = &e.kind
            && p.vertices.len() > 2
        {
            seen += 1;
            let last = p.vertices[p.vertices.len() - 1].p;
            assert!((last - end).len() < 1e-6, "arc ends at {last:?}");
        }
    }
    assert_eq!(seen, 1, "only the elliptical arc is flattened");
}

#[test]
fn svg_closed_path_with_elliptical_arcs_stays_one_polyline() {
    for path in ["M0 0 L4 0 L4 3 A3 2 0 0 1 0 0 Z", "M0 0 A2 1 0 0 1 4 0 A2 1 0 0 1 0 0 Z"] {
        let svg = format!("{SVG_PAGE}<path d=\"{path}\"/></svg>");
        let d = read(svg.as_bytes(), "c.svg").unwrap();
        assert_eq!(kinds(&d), ["Polyline"], "{path}");
        let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
        assert!(p.closed, "{path}");
        let last = p.vertices[p.vertices.len() - 1].p;
        assert!((last - Vec2::new(0.0, 10.0)).len() < 1e-6, "{path} ends at {last:?}");
    }
}

#[test]
fn svg_long_closed_path_with_elliptical_arcs_reads_as_one_polyline() {
    // 2,002 half ellipses flatten to more vertices than a spline may have control points.
    let arcs = "A100 50 0 0 1 200 0 A100 50 0 0 1 0 0 ".repeat(1001);
    let svg = format!("{SVG_PAGE}<path d=\"M0 0 {arcs}L0 5 Z\"/></svg>");
    let d = read(svg.as_bytes(), "long.svg").unwrap();
    assert_eq!(kinds(&d), ["Polyline"]);
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    assert!(p.closed && p.vertices.len() > 100_001, "{} vertices", p.vertices.len());
    let start = Vec2::new(0.0, 10.0);
    assert!((p.vertices[0].p - start).len() < 1e-6);
    let back = p.vertices[p.vertices.len() - 2].p;
    assert!((back - start).len() < 1e-6, "the arcs end at {back:?}");
}

#[test]
fn svg_sheared_arc_chords_stay_within_tolerance() {
    let svg = format!("{SVG_PAGE}<path transform=\"matrix(1 0 1 1 0 0)\" d=\"M100 0 A100 100 0 0 1 -100 0\"/></svg>");
    let d = read(svg.as_bytes(), "h.svg").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    let chords = p.vertices.len() - 1;
    for (k, pair) in p.vertices.windows(2).enumerate() {
        let t = std::f64::consts::PI * (k as f64 + 0.5) / chords as f64;
        let on_curve = Vec2::new(100.0 * (t.cos() + t.sin()), 10.0 - 100.0 * t.sin());
        let chord_mid = Vec2::new((pair[0].p.x + pair[1].p.x) / 2.0, (pair[0].p.y + pair[1].p.y) / 2.0);
        assert!((chord_mid - on_curve).len() <= 0.05 + 1e-9, "chord {k} strays from the arc");
    }
}

#[test]
fn svg_arc_chords_stay_within_tolerance_under_a_tiny_scale() {
    // Radius 1e171 times 1e-170 is a radius of 10 (before the page's own scale).
    let svg = format!("{SVG_PAGE}<path transform=\"scale(1e-170)\" d=\"M1e171 0 A1e171 1e171 0 0 1 -1e171 0\"/></svg>");
    let d = read(svg.as_bytes(), "tiny.svg").unwrap();
    let p = first(&d, |k| if let EntityKind::LwPolyline(p) = k { Some(p.clone()) } else { None });
    let r = (p.vertices[0].p - p.vertices[p.vertices.len() - 1].p).len() / 2.0;
    let chord_error = r * (1.0 - (std::f64::consts::PI / (p.vertices.len() - 1) as f64 / 2.0).cos());
    assert!(chord_error <= 0.05 + 1e-9, "{} chords of a radius {r} arc", p.vertices.len() - 1);
}

#[test]
fn svg_zero_radius_arc_is_a_line_to_its_end() {
    // SVG 1.1 F.6.2: an arc with rx or ry of 0 is a straight line to its end point.
    let line = read(format!("{SVG_PAGE}<path d=\"M0 0 L10 0 L10 10 Z\"/></svg>").as_bytes(), "line.svg").unwrap();
    for radii in ["0 0", "5 0", "0 5"] {
        let svg = format!("{SVG_PAGE}<path d=\"M0 0 A{radii} 0 0 1 10 0 L10 10 Z\"/></svg>");
        let arc = read(svg.as_bytes(), "arc.svg").unwrap();
        assert_eq!(geometry(&arc), geometry(&line), "radii {radii}");
    }
}

#[test]
fn svg_smooth_quadratic_has_two_coordinates() {
    let smooth = format!("{SVG_PAGE}<path d=\"M0 0 Q3 3 6 0 T12 0\"/></svg>");
    let explicit = format!("{SVG_PAGE}<path d=\"M0 0 Q3 3 6 0 Q9 -3 12 0\"/></svg>");
    let smooth = read(smooth.as_bytes(), "smooth.svg").unwrap();
    let explicit = read(explicit.as_bytes(), "explicit.svg").unwrap();
    assert_eq!(geometry(&smooth), geometry(&explicit));
}

#[test]
fn svg_group_transforms_apply() {
    let svg = format!("{SVG_PAGE}<g transform=\"translate(5,2)\"><line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"0\"/></g></svg>");
    let d = read(svg.as_bytes(), "t.svg").unwrap();
    let l = first(&d, |k| if let EntityKind::Line(l) = k { Some(l.clone()) } else { None });
    assert!((l.a - Vec3::new(5.0, 8.0, 0.0)).len() < 1e-9, "{l:?}");
    assert!((l.b - Vec3::new(15.0, 8.0, 0.0)).len() < 1e-9, "{l:?}");
}

/// The geometry of everything read, for comparing two readings of one drawing.
fn geometry(d: &Drawing) -> String {
    format!("{:?}", d.model.iter().map(|e| &e.kind).collect::<Vec<_>>())
}

/// `transform` on a shape element (SVG 1.1 §7.5, every graphics element takes one) maps it as
/// the same transform on a group around it would: for every shape kind, composed after the
/// parent group's, and not passed on to the next sibling.
#[test]
fn svg_element_transforms_apply_like_a_group_around_the_element() {
    let read_svg = |body: &str| read(format!("{SVG_PAGE}{body}</svg>").as_bytes(), "t.svg").unwrap();
    let shapes = [
        r#"<rect x="1" y="1" width="4" height="3"/>"#,
        r#"<circle cx="5" cy="5" r="2"/>"#,
        r#"<ellipse cx="5" cy="5" rx="3" ry="1"/>"#,
        r#"<line x1="0" y1="0" x2="4" y2="2"/>"#,
        r#"<polyline points="0,0 2,0 2,2"/>"#,
        r#"<polygon points="0,0 2,0 1,1"/>"#,
        r#"<path d="M1 1 L4 1 A2 2 0 0 1 6 3 C7 3 8 4 8 5"/>"#,
    ];
    for t in ["translate(5,2)", "rotate(30 5 5)", "scale(2,1)", "skewX(20)", "matrix(1 0.2 0 1 3 -1)"] {
        for shape in shapes {
            let on_element = shape.replacen("/>", &format!(r#" transform="{t}"/>"#), 1);
            let in_group = format!(r#"<g transform="{t}">{shape}</g>"#);
            assert_eq!(geometry(&read_svg(&on_element)), geometry(&read_svg(&in_group)), "{t} on {shape}");
        }
    }
    // A rotated circle stays a circle; a skewed one is an ellipse.
    assert_eq!(kinds(&read_svg(r#"<circle cx="5" cy="5" r="2" transform="rotate(30)"/>"#)), ["Circle"]);
    assert_eq!(kinds(&read_svg(r#"<circle cx="5" cy="5" r="2" transform="skewX(20)"/>"#)), ["Ellipse"]);
    // Inside a group: the group's transform, then the element's.
    let nested = read_svg(r#"<g transform="scale(2)"><line x1="0" y1="0" x2="1" y2="0" transform="translate(1,0)"/></g>"#);
    let both = read_svg(r#"<g transform="scale(2)"><g transform="translate(1,0)"><line x1="0" y1="0" x2="1" y2="0"/></g></g>"#);
    assert_eq!(geometry(&nested), geometry(&both));
    // Written with an end tag too, and the next sibling keeps its own place.
    let d = read_svg(r#"<line x1="0" y1="0" x2="1" y2="0" transform="translate(5,0)"></line><line x1="0" y1="0" x2="1" y2="0"/>"#);
    let lines: Vec<Line> = d.model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.clone()) } else { None }).collect();
    assert_eq!(lines.len(), 2);
    assert!((lines[0].a - Vec3::new(5.0, 10.0, 0.0)).len() < 1e-9, "{:?}", lines[0]);
    assert!((lines[1].a - Vec3::new(0.0, 10.0, 0.0)).len() < 1e-9, "{:?}", lines[1]);
}

#[test]
fn svg_viewbox_scaling_and_mm_units() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 200 100"><circle cx="100" cy="50" r="50"/></svg>"#;
    let d = read(svg.as_bytes(), "vb.svg").unwrap();
    let c = first(&d, |k| if let EntityKind::Circle(c) = k { Some(c.clone()) } else { None });
    assert!((c.radius - 5.0).abs() < 1e-9, "{c:?}");
    assert!((c.center.x - 10.0).abs() < 1e-9 && (c.center.y - 5.0).abs() < 1e-9, "{c:?}");
}

#[test]
fn svg_viewbox_with_px_or_unitless_root_size_uses_reference_pixel() {
    for w in ["800", "800px"] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="600" viewBox="0 0 400 300"><line x1="0" y1="0" x2="400" y2="0"/></svg>"#
        );
        let d = read(svg.as_bytes(), "vb.svg").unwrap();
        let l = first(&d, |k| if let EntityKind::Line(l) = k { Some(l.clone()) } else { None });
        assert!((l.b.x - 800.0 * 25.4 / 96.0).abs() < 1e-9, "{w}: {l:?}");
    }
}

#[test]
fn svg_inkscape_layers_are_kept() {
    let svg = format!(
        "{SVG_PAGE}<g inkscape:groupmode=\"layer\" inkscape:label=\"Cut\"><rect x=\"0\" y=\"0\" width=\"2\" height=\"2\"/></g>\
         <g inkscape:groupmode=\"layer\" inkscape:label=\"Engrave\"><circle cx=\"5\" cy=\"5\" r=\"1\"/></g></svg>",
        SVG_PAGE = SVG_PAGE.replace("<svg ", "<svg xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" ")
    );
    let d = read(svg.as_bytes(), "layers.svg").unwrap();
    let layers: Vec<&str> = d.layers.iter().map(|l| l.name.as_str()).collect();
    assert!(layers.contains(&"Cut") && layers.contains(&"Engrave"), "{layers:?}");
    let per_layer = |name: &str| d.model.iter().filter(|e| e.common.layer == name).count();
    assert_eq!(per_layer("Cut"), 1);
    assert_eq!(per_layer("Engrave"), 1);
}

#[test]
fn svg_hidden_and_defs_subtrees_are_skipped() {
    let svg = format!(
        "{SVG_PAGE}<defs><rect x=\"0\" y=\"0\" width=\"9\" height=\"9\"/></defs><text x=\"0\" y=\"0\">hi</text>\
         <rect x=\"0\" y=\"0\" width=\"1\" height=\"1\" display=\"none\"/><rect x=\"0\" y=\"0\" width=\"1\" height=\"1\" style=\"fill:red;display:none\"/>\
         <rect x=\"1\" y=\"1\" width=\"2\" height=\"2\"/></svg>"
    );
    let d = read(svg.as_bytes(), "skip.svg").unwrap();
    assert_eq!(kinds(&d), ["Polyline"]);
}

/// #627: what the reader doesn't read yet (text, raster images, `<use>` copies, style sheets,
/// rounded corners) is named in a read note instead of being left out silently; what isn't drawn
/// (in `<defs>` or hidden) isn't counted.
#[test]
fn svg_left_out_content_is_noted() {
    let svg = format!(
        "{SVG_PAGE}<defs><style>.a {{ stroke: red }}</style><text>in defs</text><rect id=\"r\" width=\"1\" height=\"1\"/></defs>\
         <text x=\"0\" y=\"5\">one</text><text x=\"0\" y=\"8\"><tspan>two</tspan></text><text display=\"none\">hidden</text>\
         <image href=\"a.png\" width=\"2\" height=\"2\"/><use href=\"#r\"/><use href=\"#r\" x=\"3\"></use>\
         <rect x=\"1\" y=\"1\" width=\"4\" height=\"3\" rx=\"1\"/><rect x=\"6\" y=\"1\" width=\"4\" height=\"3\"/></svg>"
    );
    let d = read(svg.as_bytes(), "left-out.svg").unwrap();
    assert_eq!(kinds(&d), ["Polyline", "Polyline"]);
    assert_eq!(
        d.read_notes,
        ["SVG: CADCraft doesn't read these yet, so they were left out: 2 texts, 1 raster image, 2 `<use>` copies, \
          1 `<style>` sheet (its class rules aren't applied), 1 rectangle with rounded corners (drawn square)"]
    );
    let plain = read(format!("{SVG_PAGE}<rect x=\"1\" y=\"1\" width=\"4\" height=\"3\"/></svg>").as_bytes(), "a.svg").unwrap();
    assert!(plain.read_notes.is_empty(), "{:?}", plain.read_notes);
}

#[test]
fn svgz_gunzips_to_the_same_drawing() {
    let svg = format!("{SVG_PAGE}<rect x=\"1\" y=\"1\" width=\"4\" height=\"3\"/></svg>");
    let plain = read(svg.as_bytes(), "a.svg").unwrap();
    let packed = read(&gzip_of(svg.as_bytes()), "a.svgz").unwrap();
    assert_eq!(kinds(&plain), kinds(&packed));
    assert_eq!(plain.model.iter().map(|e| &e.kind).collect::<Vec<_>>(), packed.model.iter().map(|e| &e.kind).collect::<Vec<_>>());
}

#[test]
fn svgz_checks_the_gzip_trailer_and_combines_members() {
    let svg = format!("{SVG_PAGE}<circle cx=\"5\" cy=\"5\" r=\"1\"/></svg>");
    let split = svg.len() / 2;
    let mut members = gzip_of(&svg.as_bytes()[..split]);
    members.extend(gzip_of(&svg.as_bytes()[split..]));
    let plain = read(svg.as_bytes(), "a.svg").unwrap();
    let decoded = read(&members, "a.svgz").unwrap();
    assert_eq!(plain.model.iter().map(|e| &e.kind).collect::<Vec<_>>(), decoded.model.iter().map(|e| &e.kind).collect::<Vec<_>>());

    let mut corrupt = gzip_of(svg.as_bytes());
    let crc_offset = corrupt.len() - 8;
    corrupt[crc_offset] ^= 1;
    assert!(read(&corrupt, "a.svgz").is_err());
}

#[test]
fn svgz_open_and_svg_export_follow_the_public_dispatch() {
    let source = format!("{SVG_PAGE}<line x1=\"1\" y1=\"2\" x2=\"9\" y2=\"7\"/></svg>");
    let drawing = read(&gzip_of(source.as_bytes()), "input.svgz").unwrap();
    assert_eq!(kinds(&drawing), ["Line"]);
    let output = write(&drawing, "output.svg").unwrap();
    assert!(std::str::from_utf8(&output).unwrap().contains("<polyline"));
    let reopened = read(&output, "output.svg").unwrap();
    assert!(!reopened.model.is_empty());
}

#[test]
fn svg_read_dispatches_by_extension() {
    let svg = format!("{SVG_PAGE}<circle cx=\"5\" cy=\"5\" r=\"1\"/></svg>");
    assert!(read(svg.as_bytes(), "a.svg").is_ok());
    assert!(read(&gzip_of(svg.as_bytes()), "a.svgz").is_ok());
}

#[test]
fn svg_hostile_input_errors_without_panicking() {
    let deep = format!("{SVG_PAGE}{}<line x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"/>{}</svg>", "<g>".repeat(200), "</g>".repeat(200));
    for (bytes, name) in [
        (b"not xml at all".to_vec(), "a.svg"),
        (Vec::new(), "a.svg"),
        (b"<svg><rect x=\"1e309\" width=\"NaN\" height=\"inf\"/></svg>".to_vec(), "a.svg"),
        (deep.clone().into_bytes(), "a.svg"),
        (b"<svg><path d=\"M0 0 X5 5\"/></svg>".to_vec(), "a.svg"),
        (b"<svg><path d=\"M0 0 L\"/></svg>".to_vec(), "a.svg"),
        (b"<svg><path d=\"M0 0 A1 1 0 5 1 2 2\"/></svg>".to_vec(), "a.svg"),
        (b"<svg><polyline points=\"1 2 3\"/></svg>".to_vec(), "a.svg"),
        (b"<svg><g transform=\"bogus(1)\"><rect width=\"1\" height=\"1\"/></g></svg>".to_vec(), "a.svg"),
        (vec![0x1f, 0x8b, 8, 0, b'j', b'u', b'n', b'k', 0, 0, 0, 0, 0, 0, 0, 0], "a.svgz"),
        (vec![0xff, 0xfe, 0x00, 0x01, 0x02, 0x03], "a.svg"),
    ] {
        let _ = read(&bytes, name);
    }
    let deep = read(deep.as_bytes(), "a.svg");
    assert!(deep.is_err(), "200 nested groups are refused, not walked");
}

#[test]
fn svg_coordinates_that_overflow_are_left_out() {
    // Every number is finite; relative steps and transforms overflow them to infinity or NaN.
    let svg = format!(
        "{SVG_PAGE}<path d=\"M1e308 0 l1e308 0\"/><rect x=\"1e308\" width=\"1e308\" height=\"1\"/>\
         <g transform=\"scale(1e308)\"><line x1=\"1e308\" y1=\"0\" x2=\"1\" y2=\"1\"/><circle r=\"1e308\"/></g>\
         <g transform=\"scale(1e308,1)\"><ellipse rx=\"1e308\" ry=\"1\"/><path d=\"M0 0 C1e308 0 1 1 2 2\"/></g>\
         <line x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"/></svg>"
    );
    let d = read(svg.as_bytes(), "huge.svg").unwrap();
    assert_eq!(kinds(&d), ["Line"]);
    assert_eq!(d.read_notes, ["SVG: 6 shapes were left out as invalid: their coordinates or size are too large to represent"]);
}

#[test]
fn svg_shapes_whose_extents_overflow_are_left_out() {
    // A finite centre and radius whose sum overflows; the same scale on smaller values stays
    // representable.
    let svg = format!("{SVG_PAGE}<g transform=\"scale(1e308)\"><circle cx=\"1\" cy=\"0\" r=\"1\"/><circle cx=\"0.5\" cy=\"0\" r=\"0.5\"/></g></svg>");
    let d = read(svg.as_bytes(), "huge.svg").unwrap();
    assert_eq!(kinds(&d), ["Circle"]);
    let c = first(&d, |k| if let EntityKind::Circle(c) = k { Some(c.clone()) } else { None });
    assert!((c.radius - 5e307).abs() < 1e293, "{}", c.radius);
    assert_eq!(d.read_notes, ["SVG: 1 shape was left out as invalid: its coordinates or size are too large to represent"]);
}

/// A shape too large to represent is invalid, not something CADCraft doesn't read yet: it gets a
/// note of its own.
#[test]
fn svg_too_large_shapes_are_noted_apart_from_unread_content() {
    let svg = format!("{SVG_PAGE}<text x=\"0\" y=\"5\">one</text><path d=\"M1e308 0 l1e308 0\"/><line x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"/></svg>");
    let d = read(svg.as_bytes(), "huge.svg").unwrap();
    assert_eq!(kinds(&d), ["Line"]);
    assert_eq!(
        d.read_notes,
        [
            "SVG: CADCraft doesn't read these yet, so they were left out: 1 text",
            "SVG: 1 shape was left out as invalid: its coordinates or size are too large to represent"
        ]
    );
}

#[test]
fn svg_shapes_left_out_still_count_against_the_vertex_budget() {
    // Each arc flattens to 10,000 chords under the non-uniform scale, and the doubled translation
    // overflows to infinity, so each is left out; 820 of them make more than the 8,000,000 vertices
    // a file may generate.
    let arcs = "A1e9 1e9 0 0 1 2e9 0 A1e9 1e9 0 0 1 0 0 ".repeat(410);
    let svg = format!("{SVG_PAGE}<g transform=\"translate(1e308 0) translate(1e308 0) scale(2 1)\"><path d=\"M0 0 {arcs}\"/></g></svg>");
    let err = read(svg.as_bytes(), "huge.svg").err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("SVG: too much generated geometry"), "{err}");
}

#[test]
fn svg_no_geometry_yields_an_empty_drawing() {
    let svg = format!("{SVG_PAGE}</svg>");
    let d = read(svg.as_bytes(), "empty.svg").unwrap();
    assert!(kinds(&d).is_empty());
}

/// An application data group inside a kept XRECORD — the AcDs thumbnail schema's
/// `{ATTRRECORD 341 h 2 name 280 1 291 1 ATTRRECORD}` — is written back as read. It used to be
/// collapsed into a handle list: the handle came out under group 291 (a bool) and the name and
/// flags were dropped, which strict DXF readers (ezdxf) reject outright.
#[test]
fn kept_xrecord_application_group_roundtrips_as_read() {
    let dxf = "0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n3\nTD_SCHEMA\n350\n20\n\
0\nXRECORD\n5\n20\n330\nC\n100\nAcDbXrecord\n280\n1\n1\nAcDb_Thumbnail_Schema\n\
102\n{ATTRRECORD\n341\n21\n2\nAcDbDs::TreatedAsObjectData\n280\n1\n291\n1\n102\nATTRRECORD}\n\
0\nXRECORD\n5\n21\n330\n20\n100\nAcDbXrecord\n280\n1\n1\nTarget\n\
0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let out = write_dxf(&d);
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    let at = lines.iter().position(|l| *l == "{ATTRRECORD").expect("group kept");
    // The group keeps its own shape: a reference under 341, then the name, flag and bool.
    assert_eq!(lines[at + 1], "341", "reference group code: {:?}", &lines[at..at + 12]);
    assert!(lines[at + 2] != "0" && !lines[at + 2].is_empty());
    assert_eq!(&lines[at + 3..at + 5], &["2", "AcDbDs::TreatedAsObjectData"]);
    assert_eq!(&lines[at + 5..at + 7], &["280", "1"]);
    assert_eq!(&lines[at + 7..at + 9], &["291", "1"]);
    assert_eq!(&lines[at + 9..at + 11], &["102", "ATTRRECORD}"]);
    // And no handle is written under a bool code anywhere.
    assert!(!out.contains("291\n2"), "no handle may be written under a bool code");
}

/// A group of references under different codes (a layer's linetype in one viewport: 335 the
/// viewport, 343 the linetype) keeps each code, and both places when one object is gone. A
/// handle list still drops what is gone.
#[test]
fn kept_xrecord_group_of_references_keeps_each_code() {
    let dxf = "0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n3\nTD_OVERRIDES\n350\n20\n\
0\nXRECORD\n5\n20\n102\n{ACAD_REACTORS\n330\n99\n330\n21\n102\n}\n330\nC\n100\nAcDbXrecord\n280\n1\n\
102\n{ADSK_LYR_LINETYPE_OVERRIDE\n335\n21\n343\n22\n102\n}\n\
102\n{ADSK_LYR_LINETYPE_OVERRIDE\n335\n21\n343\n99\n102\n}\n\
0\nXRECORD\n5\n21\n330\n20\n100\nAcDbXrecord\n280\n1\n1\nViewport\n\
0\nXRECORD\n5\n22\n330\n20\n100\nAcDbXrecord\n280\n1\n1\nLinetype\n\
0\nENDSEC\n0\nEOF\n";
    let p = dxf_pairs(&write_dxf(&read_dxf(dxf.as_bytes()).expect("read")));
    let records = dxf_records(&p, "XRECORD");
    let handle = |name: &str| records.iter().find(|r| group(r, "1") == Some(name)).and_then(|r| group(r, "5")).expect("target kept");
    let (viewport, linetype) = (handle("Viewport"), handle("Linetype"));
    let kept = records.iter().find(|r| group(r, "335").is_some()).expect("override kept");
    // What each `{NAME` group of the record holds.
    let held = |name: &str| -> Vec<Vec<(&str, &str)>> {
        let starts = kept.iter().enumerate().filter(|(_, (c, v))| c == "102" && v == name).map(|(i, _)| i + 1);
        starts.map(|i| kept[i..].iter().take_while(|(c, _)| c != "102").map(|(c, v)| (c.as_str(), v.as_str())).collect()).collect()
    };
    assert_eq!(held("{ADSK_LYR_LINETYPE_OVERRIDE"), [[("335", viewport), ("343", linetype)], [("335", viewport), ("343", "0")]]);
    assert_eq!(held("{ACAD_REACTORS"), [[("330", viewport)]]);
}

// ---------- plot transparency ----------

/// A black line under a red solid at `percent` transparency (drawn after it, so on top).
fn transparent_over_line(percent: u8) -> Drawing {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(-10.0, 30.0, 0.0), b: Vec3::new(110.0, 30.0, 0.0) })).unwrap();
    let corners = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 0.0), Vec3::new(0.0, 60.0, 0.0), Vec3::new(100.0, 60.0, 0.0)];
    let red = Common { color: Color::Index(1), transparency: Transparency::Percent(percent), ..Common::default() };
    d.add(&Space::Model, red, EntityKind::Solid(Solid { corners })).unwrap();
    d
}

#[test]
fn pdf_plots_transparency_only_when_asked() {
    let d = transparent_over_line(50);
    let opts = |extra: serde_json::Value| {
        let mut o = serde_json::json!({"paper": "A4", "compress": false});
        if let (Some(o), Some(e)) = (o.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        o
    };
    let on = plot(&d, &Space::Model, &opts(serde_json::json!({"plotTransparency": true}))).unwrap();
    let content = check_pdf(&on);
    // One graphics state: fill alpha 0.5 (strokes stay opaque).
    assert_eq!(pdf_read::read(&on).pages[0].alphas, [(1.0, 0.5)]);
    // The line is opaque, the solid at half alpha.
    let ops = pdf_read::ops(&content);
    assert!(ops.windows(2).any(|w| w[0].op == "gs" && w[1].op == "rg" && w[1].nums == [1.0, 0.0, 0.0]), "{content}");
    assert_eq!(pdf_read::count(&content, "gs"), 1, "{content}");
    // Off (the default, and explicitly): no graphics states, and the same bytes either way.
    let off = plot(&d, &Space::Model, &opts(serde_json::json!({}))).unwrap();
    assert_eq!(off, plot(&d, &Space::Model, &opts(serde_json::json!({"plotTransparency": false}))).unwrap());
    assert!(pdf_read::read(&off).pages[0].alphas.is_empty() && pdf_read::count(&check_pdf(&off), "gs") == 0);
    // On, but nothing transparent: the same bytes as off.
    let opaque = transparent_over_line(0);
    assert_eq!(
        plot(&opaque, &Space::Model, &opts(serde_json::json!({"plotTransparency": true}))).unwrap(),
        plot(&opaque, &Space::Model, &opts(serde_json::json!({}))).unwrap()
    );
    // A hostile flag is ignored (off).
    assert_eq!(plot(&d, &Space::Model, &opts(serde_json::json!({"plotTransparency": "yes"}))).unwrap(), off);
}

#[test]
fn layout_page_setup_plot_transparency_is_used() {
    let mut d = transparent_over_line(90);
    let paper = Space::Paper(d.layouts[0].name.clone());
    let corners = [Vec3::new(1.0, 1.0, 0.0), Vec3::new(5.0, 1.0, 0.0), Vec3::new(1.0, 4.0, 0.0), Vec3::new(5.0, 4.0, 0.0)];
    let faint = Common { color: Color::Index(5), transparency: Transparency::Percent(90), ..Common::default() };
    d.add(&paper, faint, EntityKind::Solid(Solid { corners })).unwrap();
    let raw = serde_json::json!({"compress": false});
    let alphas = |d: &Drawing, o: &serde_json::Value| pdf_read::read(&plot(d, &paper, o).unwrap()).pages[0].alphas.clone();
    assert!(alphas(&d, &raw).is_empty());
    d.layouts[0].page.plot_transparency = true;
    let on = alphas(&d, &raw);
    assert!(on.iter().any(|(_, f)| (f - 0.1).abs() < 1e-6), "the faint solid fills at alpha 0.1: {on:?}");
    // The plot's own option wins over the page setup.
    assert!(alphas(&d, &serde_json::json!({"compress": false, "plotTransparency": false})).is_empty());
}

#[test]
fn png_and_svg_plots_blend_transparency_when_asked() {
    let d = transparent_over_line(50);
    let png = |on: Option<bool>| {
        let mut o = serde_json::json!({"output": "png", "resolution": 50, "width": 210, "height": 297, "landscape": true});
        if let (Some(on), Some(o)) = (on, o.as_object_mut()) {
            o.insert("plotTransparency".into(), serde_json::json!(on));
        }
        plotter::plot(&d, &Space::Model, &o).unwrap()
    };
    let decode = |bytes: &[u8]| tiny_skia::Pixmap::decode_png(bytes).unwrap();
    // The centre of the sheet is inside the solid (the drawing is fitted to the paper).
    let centre = |pm: &tiny_skia::Pixmap| {
        let c = pm.pixel(pm.width() / 2, pm.height() / 2 + 20).unwrap();
        (c.red(), c.green(), c.blue())
    };
    assert_eq!(centre(&decode(&png(None))), (255, 0, 0), "off: opaque red");
    assert_eq!(png(None), png(Some(false)));
    let (r, g, b) = centre(&decode(&png(Some(true))));
    assert!(r == 255 && g.abs_diff(127) <= 2 && b.abs_diff(127) <= 2, "half red on white paper: {:?}", (r, g, b));
    let svg = |on: bool| {
        let o = serde_json::json!({"output": "svg", "plotTransparency": on});
        String::from_utf8(plotter::plot(&d, &Space::Model, &o).unwrap()).unwrap()
    };
    assert!(svg(true).contains(r##"fill="#ff0000" opacity="0.50""##), "{}", svg(true));
    assert!(!svg(false).contains("opacity"));
}

#[test]
fn view_exports_draw_transparency() {
    let d = transparent_over_line(50);
    let svg = String::from_utf8(write(&d, "a.svg").unwrap()).unwrap();
    assert!(svg.contains(r#"opacity="0.50""#));
    assert_ne!(write(&d, "a.png").unwrap(), write(&transparent_over_line(0), "a.png").unwrap());
}

/// A line under a frameless wipeout at `percent` transparency (drawn after it, so on top).
fn wipeout_over_line(percent: u8) -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("WIPEOUTFRAME", 0);
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(-10.0, 30.0, 0.0), b: Vec3::new(110.0, 30.0, 0.0) })).unwrap();
    let boundary = vec![Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, 60.0), Vec2::new(0.0, 60.0)];
    let faded = Common { transparency: Transparency::Percent(percent), ..Common::default() };
    d.add(&Space::Model, faded, EntityKind::Wipeout(Wipeout { boundary })).unwrap();
    d
}

#[test]
fn exports_fade_what_is_under_a_transparent_wipeout() {
    // SVG: the white mask carries the wipeout's opacity; an opaque wipeout's carries none.
    let svg = |d: &Drawing| String::from_utf8(write(d, "a.svg").unwrap()).unwrap();
    let half = svg(&wipeout_over_line(50));
    assert!(half.contains(r##"fill="#ffffff" opacity="0.50""##), "{half}");
    assert!(!svg(&wipeout_over_line(0)).contains("opacity"));
    // PDF: one graphics state, the mask's fill at alpha 0.5; none for an opaque wipeout.
    let pdf = |d: &Drawing| plot(d, &Space::Model, &serde_json::json!({"paper": "A4", "compress": false, "plotTransparency": true})).unwrap();
    assert_eq!(pdf_read::read(&pdf(&wipeout_over_line(50))).pages[0].alphas, [(1.0, 0.5)]);
    assert!(pdf_read::read(&pdf(&wipeout_over_line(0))).pages[0].alphas.is_empty());
}

#[test]
fn pdf_strokes_overlapping_transparent_objects_one_by_one() {
    // Two crossing lines, ByLayer on layer `layer_t` percent transparent.
    let crossing = |layer_t: u8| {
        let mut d = Drawing::new_metric();
        d.layers.push(Layer { name: "Glass".into(), color: Color::Index(5), transparency: layer_t, ..Layer::default() });
        let on = || Common { layer: "Glass".into(), ..Common::default() };
        d.add(&Space::Model, on(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 100.0, 0.0) })).unwrap();
        d.add(&Space::Model, on(), EntityKind::Line(Line { a: Vec3::new(0.0, 100.0, 0.0), b: Vec3::new(100.0, 0.0, 0.0) })).unwrap();
        d
    };
    let content = |d: &Drawing, on: bool| {
        check_pdf(&plot(d, &Space::Model, &serde_json::json!({"paper": "A4", "compress": false, "plotTransparency": on})).unwrap())
    };
    // 50 %: each line is its own stroke, so they build up where they cross.
    let glass = content(&crossing(50), true);
    assert!(pdf_read::count(&glass, "gs") > 0, "{glass}");
    let page =
        pdf_read::read(&plot(&crossing(50), &Space::Model, &serde_json::json!({"paper": "A4", "plotTransparency": true})).unwrap()).pages.remove(0);
    assert!(page.alphas.contains(&(0.5, 1.0)), "strokes at half alpha: {:?}", page.alphas);
    assert_eq!(pdf_read::count(&glass, "S"), 2, "{glass}");
    // Opaque: one path as before, whether the option is on or off.
    let opaque = content(&crossing(0), true);
    assert_eq!(pdf_read::count(&opaque, "S"), 1, "{opaque}");
    assert_eq!(opaque, content(&crossing(0), false));
    // Transparency off: the transparent layer plots as before too.
    assert_eq!(content(&crossing(50), false), opaque);
}

#[test]
fn pdf_strokes_each_transparent_primitive_inside_a_block() {
    // One block reference whose two children cross: they share the reference's handle.
    let crossing_block = |t: u8| {
        let mut d = Drawing::new_metric();
        let mut blk = Block::new("X");
        for (i, (a, b)) in [((0.0, 0.0), (100.0, 100.0)), ((0.0, 100.0), (100.0, 0.0))].into_iter().enumerate() {
            let line = Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) };
            let mut e = Entity::new(Handle(i as u64 + 1), EntityKind::Line(line));
            e.common = Common { color: Color::Index(1), transparency: Transparency::ByBlock, ..Common::default() };
            blk.entities.push(e);
        }
        d.blocks.insert("X".into(), std::sync::Arc::new(blk));
        let ins = Insert {
            block: "X".into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        d.add(&Space::Model, Common { transparency: Transparency::Percent(t), ..Common::default() }, EntityKind::Insert(ins)).unwrap();
        d
    };
    let content = |d: &Drawing, on: bool| {
        check_pdf(&plot(d, &Space::Model, &serde_json::json!({"paper": "A4", "compress": false, "plotTransparency": on})).unwrap())
    };
    let half = content(&crossing_block(50), true);
    assert!(pdf_read::count(&half, "gs") > 0, "{half}");
    let page = pdf_read::read(&plot(&crossing_block(50), &Space::Model, &serde_json::json!({"paper": "A4", "plotTransparency": true})).unwrap())
        .pages
        .remove(0);
    assert!(page.alphas.contains(&(0.5, 1.0)), "strokes at half alpha: {:?}", page.alphas);
    assert_eq!(pdf_read::count(&half, "S"), 2, "{half}");
    // Opaque: one path, the same with the option on or off.
    let opaque = content(&crossing_block(0), true);
    assert_eq!(pdf_read::count(&opaque, "S"), 1, "{opaque}");
    assert_eq!(opaque, content(&crossing_block(0), false));
    assert_eq!(content(&crossing_block(50), false), opaque);
}

#[test]
fn foreign_table_reads_cell_text_height_and_keeps_style_scale() {
    // A table from another writer: no CADCraft xdata; cell 1 sets 140 before its value block
    // (the cell's text height), cell 2 only has a 140 inside the value block (a number).
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nACAD_TABLE\n100\nAcDbTable\n91\n1\n92\n2\n141\n300\n142\n900\n142\n900\n\
        171\n1\n140\n150\n301\nCELL_VALUE\n1\nA\n304\nACVALUE_END\n\
        171\n1\n301\nCELL_VALUE\n140\n42\n1\nB\n304\nACVALUE_END\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(dxf.as_bytes()).unwrap();
    let t = first(&d, |k| if let EntityKind::Table(x) = k { Some(x.clone()) } else { None });
    assert_eq!(t.cells[0][0].text_height, Some(150.0));
    assert_eq!(t.cells[0][1].text_height, None);
    // No scale of its own: the table takes its style's height.
    assert_eq!(t.text_height, TableStyle::default().text_height);
    // Written back and read again.
    let back = roundtrip(&d);
    let t2 = first(&back, |k| if let EntityKind::Table(x) = k { Some(x.clone()) } else { None });
    assert_eq!(t2.cells[0][0].text_height, Some(150.0));
    assert_eq!(t2.cells[0][1].text_height, None);
}

/// Issue #1209: a file that declares no units ($INSUNITS absent or 0) stays unitless when written
/// again; only a new drawing takes its template's units.
#[test]
fn drawing_without_insunits_stays_unitless() {
    let r12 = |extra: &str| {
        format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n{extra}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n0\nENDSEC\n0\nEOF\n"
        )
    };
    let insunits = |text: &str| {
        text.lines().map(str::trim).collect::<Vec<_>>().windows(3).find(|w| w[0] == "$INSUNITS" && w[1] == "70").map(|w| w[2].to_string())
    };
    let rewritten = |extra: &str| insunits(&write_dxf(&read_dxf(r12(extra).as_bytes()).unwrap()));
    assert_eq!(rewritten(""), Some("0".into()), "absent");
    assert_eq!(rewritten("9\n$INSUNITS\n70\n0\n"), Some("0".into()), "declared unitless");
    assert_eq!(rewritten("9\n$INSUNITS\n70\n6\n"), Some("6".into()), "declared metres");
    assert_eq!(insunits(&write_dxf(&Drawing::new_metric())), Some("4".into()));
    assert_eq!(insunits(&write_dxf(&Drawing::new_imperial())), Some("1".into()));
}

/// Constraint groups with hostile node counts, truncated nodes and a registry that doesn't match
/// the nodes are left as they are; nothing panics or loops for long.
#[test]
fn hostile_constraint_groups_never_panic() {
    use craft_dxf::Tag;
    let group = |rest: &[(i32, &str)]| {
        let mut t = vec![Tag::s(0, "ACDBASSOC2DCONSTRAINTGROUP"), Tag::s(100, "AcDbAssoc2dConstraintGroup"), Tag::s(360, "0"), Tag::s(90, "0")];
        t.extend(rest.iter().map(|(c, v)| Tag::s(*c, *v)));
        t
    };
    let many: Vec<(i32, &str)> = std::iter::repeat_n((90, "1"), 200_000).collect();
    let cases: Vec<Vec<Tag>> = vec![
        group(&[]),
        group(&[(90, "3"), (90, "0"), (90, "99999999999"), (290, "0")]),
        group(&[(90, "3"), (90, "0"), (90, "0"), (290, "0"), (90, "-5")]),
        group(&[(90, "3"), (90, "0"), (90, "0"), (290, "0"), (90, "100000"), (1, "AcFixedConstraint"), (90, "1")]),
        group(&[(90, "3"), (90, "0"), (90, "0"), (290, "0"), (90, "1"), (1, "AcFixedConstraint"), (90, "1"), (90, "1"), (90, "4")]),
        group(
            &[(90, "3"), (90, "0"), (90, "0"), (290, "0"), (90, "1"), (1, "AcFixedConstraint"), (90, "1")]
                .iter()
                .copied()
                .chain(many)
                .collect::<Vec<_>>(),
        ),
        vec![Tag::s(0, "ACDBASSOC2DCONSTRAINTGROUP")],
    ];
    // Each group's content (code, value), unchanged after each mode: a rotation keeps the
    // length, and a second mode could rotate it back.
    let pairs = |t: &[Tag]| t.iter().map(|x| (x.code, x.str())).collect::<Vec<_>>();
    for mut tags in cases {
        let before = pairs(&tags);
        for modern in [false, true] {
            crate::dxf_raw::constraint_node_order(&mut tags, modern);
            assert_eq!(pairs(&tags), before, "modern: {modern}");
        }
    }
}

#[test]
fn pdf_clips_a_primitive_beyond_the_coordinate_range() {
    let mut d = Drawing::new_metric();
    let paper = Space::Paper("Layout1".into());
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    // 4e7 mm at 1:1 is about 1.1e8 pt, past the range the writer's f32 geometry takes.
    d.add(&paper, Common::default(), EntityKind::Line(Line { a: v(10.0, 20.0), b: v(4.0e7, 20.0) })).unwrap();
    d.add(&paper, Common::default(), EntityKind::Solid(Solid { corners: [v(10.0, 50.0), v(4.0e7, 50.0), v(10.0, 60.0), v(10.0, 60.0)] })).unwrap();
    let bytes = plot(&d, &paper, &serde_json::json!({"fit": false, "scale": 1.0, "compress": false})).unwrap();
    let content = check_pdf(&bytes);
    let clip = pdf_read::clip_rect(&content).unwrap();
    // The x extent of what each paint operator paints.
    let (mut xs, mut painted) = (Vec::new(), Vec::new());
    for o in pdf_read::drawn(&content) {
        match o.op.as_str() {
            "m" | "l" => xs.push(o.nums[0]),
            "S" | "f" => painted.push((o.op, xs.drain(..).fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x))))),
            _ => {}
        }
    }
    let (stroke, fill) = (painted.iter().find(|p| p.0 == "S"), painted.iter().find(|p| p.0 == "f"));
    // Both run from inside the plot area to its right edge: the stroke to just past it.
    let (_, (lo, hi)) = stroke.expect("the line is drawn");
    assert!(*lo < clip[2] && *hi > clip[2] && *hi < clip[2] + 5.0, "line from {lo} to {hi}, clip {clip:?}");
    let (_, (lo, hi)) = fill.expect("the solid is filled");
    assert!(*lo < clip[2] && (*hi - clip[2]).abs() < 1e-3, "fill from {lo} to {hi}, clip {clip:?}");
}

#[test]
fn pdf_plots_a_zero_length_line_as_a_dot() {
    let mut d = Drawing::new_metric();
    let red = |lw| Common { color: Color::Index(1), lineweight: lw, ..Common::default() };
    // Points at 1:1 on A4, so the dot sits away from the clip edges.
    let at = Vec3::new(50.0, 50.0, 0.0);
    d.add(&Space::Model, red(Lineweight::Mm100(100)), EntityKind::Line(Line { a: at, b: at })).unwrap();
    // The x extent of what the content fills in red: the dot's diameter.
    let red_fill_width = |o: serde_json::Value| {
        let content = check_pdf(&plot(&d, &Space::Model, &o).unwrap());
        let ops = pdf_read::ops(&content);
        let start = ops.iter().position(|o| o.op == "rg" && o.nums == [1.0, 0.0, 0.0]).expect("a red fill");
        let end = start + ops[start..].iter().position(|o| o.op == "f").expect("filled");
        assert!(ops[start..end].iter().filter(|o| o.op == "c").count() == 4, "{content}");
        let xs: Vec<f64> =
            ops[start..end].iter().filter(|o| matches!(o.op.as_str(), "m" | "c")).flat_map(|o| o.nums.iter().step_by(2).copied()).collect();
        xs.iter().copied().fold(f64::MIN, f64::max) - xs.iter().copied().fold(f64::MAX, f64::min)
    };
    let opts = |lineweights: bool| serde_json::json!({"paper": "A4", "fit": false, "scale": 1.0, "compress": false, "lineweights": lineweights});
    // 1 mm lineweight: a dot 1 mm across.
    let w = red_fill_width(opts(true));
    assert!((w - 72.0 / 25.4).abs() < 0.01, "{w}");
    // A hairline still leaves a mark.
    let w = red_fill_width(opts(false));
    assert!((w - 0.25).abs() < 0.01, "{w}");
}

/// DXF text as (code, value) pairs.
fn dxf_pairs(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].trim().to_string(), c[1].trim().to_string())).collect()
}

/// The records of type `kind` in DXF pairs, each as its groups after the type.
fn dxf_records<'a>(pairs: &'a [(String, String)], kind: &str) -> Vec<&'a [(String, String)]> {
    let mut out = Vec::new();
    for (i, p) in pairs.iter().enumerate() {
        if p.0 == "0" && p.1 == kind {
            let rest = &pairs[i + 1..];
            let end = rest.iter().position(|q| q.0 == "0").unwrap_or(rest.len());
            out.push(&rest[..end]);
        }
    }
    out
}

fn group<'a>(rec: &'a [(String, String)], code: &str) -> Option<&'a str> {
    rec.iter().find(|p| p.0 == code).map(|p| p.1.as_str())
}

/// New CLASS records name the application of their type in DXF (raster images; multileaders and
/// wipeouts, #4450), and the generic one in the text for the DWG writer.
#[test]
fn class_applications_in_dxf_and_dwg_bridge() {
    let mut d = Drawing::new_imperial();
    let image = Image { path: "logo.png".into(), ..Image::default() };
    let boundary = vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 3.0)];
    let mleader = MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0)]],
        landing: Vec3::new(10.0, 5.0, 0.0),
        dogleg: 2.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 2.5,
        spline: false,
        block: None,
    };
    for kind in [EntityKind::Image(image), EntityKind::Wipeout(Wipeout { boundary }), EntityKind::MLeader(mleader)] {
        d.add(&Space::Model, Common::default(), kind).unwrap();
    }
    d.header.set_i64("WIPEOUTFRAME", 0);

    let wipeout = "WipeOut|ACAD Express Tool|www.autodesk.com";
    let applications = [
        ("IMAGE", "ISM"),
        ("IMAGEDEF", "ISM"),
        ("IMAGEDEF_REACTOR", "ISM"),
        ("RASTERVARIABLES", "ISM"),
        ("MULTILEADER", "ACDB_MLEADER_CLASS"),
        ("MLEADERSTYLE", "ACDB_MLEADERSTYLE_CLASS"),
        ("WIPEOUT", wipeout),
        ("WIPEOUTVARIABLES", wipeout),
    ];
    let (bridge, _) = dxf_write::dwg_bridge(&d, Version::R2018).unwrap();
    for (text, to_dwg) in [(dxf_2018(&d), false), (bridge, true)] {
        let pairs = dxf_pairs(&text);
        let classes = dxf_records(&pairs, "CLASS");
        for (name, application) in applications {
            let class = classes.iter().find(|r| group(r, "1") == Some(name)).unwrap_or_else(|| panic!("no CLASS {name}"));
            assert_eq!(group(class, "3"), Some(if to_dwg { "ObjectDBX Classes" } else { application }), "CLASS {name}");
        }
    }
}

/// #1812: a file whose CLASSES start with VISUALSTYLE (500) and WIDGETX (501), with proxy objects
/// of both classes and of a number past its last class, and a proxy entity of WIDGETX.
fn proxy_file() -> Vec<u8> {
    let text = String::from_utf8(write(&Drawing::new_metric(), "p.dxf").unwrap()).unwrap();
    let mut pairs = dxf_pairs(&text);
    let p = |c: &str, v: &str| (c.to_string(), v.to_string());
    let class = |name: &str, cpp: &str| {
        vec![p("0", "CLASS"), p("1", name), p("2", cpp), p("3", "ObjectDBX Classes"), p("90", "4095"), p("280", "1"), p("281", "0")]
    };
    let classes = pairs.iter().position(|q| q.0 == "2" && q.1 == "CLASSES").unwrap() + 1;
    let mut injected = class("VISUALSTYLE", "AcDbVisualStyle");
    injected.extend(class("WIDGETX", "AcDbWidgetX"));
    pairs.splice(classes..classes, injected);
    let objects = pairs.iter().position(|q| q.0 == "2" && q.1 == "OBJECTS").unwrap();
    let nod = objects + 1;
    let nod_handle = pairs[nod + 1].1.clone();
    let after = nod + pairs[nod..].iter().position(|q| q.0 == "281").unwrap() + 1;
    pairs.splice(after..after, [p("3", "ACAD_VISUALSTYLE"), p("350", "AAA0")]);
    let proxy = |h: &str, class: &str, data: &str| {
        vec![
            p("0", "ACAD_PROXY_OBJECT"),
            p("5", h),
            // An application's 102 group before the proxy's own groups holds a 91 of its own.
            p("102", "{MYAPP"),
            p("91", "7"),
            p("102", "}"),
            p("330", "AAA0"),
            p("100", "AcDbProxyObject"),
            p("90", "499"),
            p("91", class),
            p("95", "0"),
            p("70", "0"),
            p("92", "8"),
            p("310", data),
            p("94", "0"),
        ]
    };
    let mut objs = vec![
        p("0", "DICTIONARY"),
        p("5", "AAA0"),
        p("330", &nod_handle),
        p("100", "AcDbDictionary"),
        p("281", "1"),
        p("3", "Realistic"),
        p("350", "AAA1"),
        p("3", "Widget"),
        p("350", "AAA2"),
        p("3", "Stray"),
        p("350", "AAA3"),
    ];
    objs.extend(proxy("AAA1", "500", "AA"));
    objs.extend(proxy("AAA2", "501", "BB"));
    objs.extend(proxy("AAA3", "537", "CC"));
    let end = objects + pairs[objects..].iter().position(|q| q.0 == "0" && q.1 == "ENDSEC").unwrap();
    pairs.splice(end..end, objs);
    let ms = {
        let recs = dxf_records(&pairs, "BLOCK_RECORD");
        group(recs.iter().find(|r| group(r, "2") == Some("*Model_Space")).unwrap(), "5").unwrap().to_string()
    };
    let ents = pairs.iter().position(|q| q.0 == "2" && q.1 == "ENTITIES").unwrap() + 1;
    pairs.splice(
        ents..ents,
        [
            p("0", "ACAD_PROXY_ENTITY"),
            p("5", "AAA4"),
            p("330", &ms),
            p("100", "AcDbEntity"),
            p("8", "0"),
            p("100", "AcDbProxyEntity"),
            p("90", "498"),
            p("91", "501"),
            p("92", "0"),
            p("93", "0"),
            p("94", "0"),
            p("95", "0"),
            p("70", "0"),
        ],
    );
    pairs.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect::<String>().into_bytes()
}

/// #4449: a raster class read with the generic application is saved to DXF with `ISM` instead. The
/// places of the classes, which number the proxies' classes, and every other record stay as read.
#[test]
fn source_raster_classes_name_the_imaging_module() {
    const RASTER: [&str; 4] = ["IMAGE", "IMAGEDEF", "IMAGEDEF_REACTOR", "RASTERVARIABLES"];
    let p = |c: &str, v: &str| (c.to_string(), v.to_string());
    // Each record as (type, application), then the class each proxy numbers.
    let table = |pairs: &[(String, String)]| -> (Vec<(String, String)>, Vec<String>) {
        let classes: Vec<(String, String)> =
            dxf_records(pairs, "CLASS").iter().map(|r| (group(r, "1").unwrap().to_string(), group(r, "3").unwrap().to_string())).collect();
        let number =
            |r: &[(String, String)]| r.iter().skip_while(|q| !q.1.starts_with("AcDbProxy")).find(|q| q.0 == "91").unwrap().1.parse::<usize>();
        let proxies = ["ACAD_PROXY_OBJECT", "ACAD_PROXY_ENTITY"].iter().flat_map(|k| dxf_records(pairs, k));
        let of = proxies.map(|r| classes[number(r).unwrap() - 500].0.clone()).collect();
        (classes, of)
    };
    for (source, saved) in [("ObjectDBX Classes", "ISM"), ("ACME Imaging", "ACME Imaging")] {
        // The raster classes go between VISUALSTYLE and WIDGETX, whose proxies then number 505.
        let mut pairs = dxf_pairs(&String::from_utf8(proxy_file()).unwrap());
        let widget = pairs.iter().position(|q| q.0 == "1" && q.1 == "WIDGETX").unwrap() - 1;
        let raster = RASTER
            .iter()
            .flat_map(|n| [p("0", "CLASS"), p("1", n), p("2", "AcDbRaster"), p("3", source), p("90", "0"), p("280", "0"), p("281", "0")]);
        pairs.splice(widget..widget, raster);
        pairs.iter_mut().filter(|q| q.0 == "91" && q.1 == "501").for_each(|q| q.1 = "505".to_string());
        let bytes = pairs.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect::<String>().into_bytes();

        let d = read(&bytes, "p.dxf").unwrap();
        let (classes, proxies) = table(&dxf_pairs(&write_dxf(&d)));
        let app = |n: &str| if RASTER.contains(&n) { saved } else { "ObjectDBX Classes" };
        let want: Vec<(String, String)> =
            ["VISUALSTYLE"].iter().chain(&RASTER).chain(&["WIDGETX"]).map(|n| (n.to_string(), app(n).to_string())).collect();
        assert_eq!(classes[..want.len()], want, "source application {source}");
        assert_eq!(proxies, ["VISUALSTYLE", "WIDGETX", "WIDGETX"], "source application {source}");
        // What goes to the DWG writer keeps the names as read.
        let (bridge, _) = dxf_write::dwg_bridge(&d, Version::R2018).unwrap();
        let kept = table(&dxf_pairs(&bridge)).0;
        let applications: Vec<&str> = kept.iter().filter(|c| RASTER.contains(&c.0.as_str())).map(|c| c.1.as_str()).collect();
        assert_eq!(applications, [source; 4], "for the DWG writer");
    }
}

/// #4449: the same without proxies, when the class comes with a kept object: an IMAGEDEF that no
/// image uses, in a dictionary entry CADCraft doesn't model.
#[test]
fn a_kept_image_definition_names_the_imaging_module() {
    let mut pairs = dxf_pairs(&write_dxf(&Drawing::new_metric()));
    let p = |c: &str, v: &str| (c.to_string(), v.to_string());
    let classes = pairs.iter().position(|q| q.1 == "CLASSES").unwrap() + 1;
    pairs.splice(classes..classes, [p("0", "CLASS"), p("1", "IMAGEDEF"), p("2", "AcDbRasterImageDef"), p("3", "ObjectDBX Classes")]);
    let nod = pairs.iter().position(|q| q.1 == "OBJECTS").unwrap() + 1;
    let nod_handle = pairs[nod + 1].1.clone();
    let entries = nod + pairs[nod..].iter().position(|q| q.0 == "281").unwrap() + 1;
    pairs.splice(entries..entries, [p("3", "SCANS"), p("350", "AAA1")]);
    let end = nod + pairs[nod..].iter().position(|q| q.1 == "ENDSEC").unwrap();
    pairs.splice(end..end, [p("0", "IMAGEDEF"), p("5", "AAA1"), p("330", &nod_handle), p("100", "AcDbRasterImageDef"), p("1", "scan.png")]);
    let bytes = pairs.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect::<String>().into_bytes();

    let saved = dxf_pairs(&write_dxf(&read(&bytes, "scan.dxf").unwrap()));
    assert_eq!(dxf_records(&saved, "IMAGEDEF").len(), 1, "the definition is kept");
    let applications: Vec<_> =
        dxf_records(&saved, "CLASS").iter().filter(|r| group(r, "1") == Some("IMAGEDEF")).map(|r| group(r, "3").unwrap().to_string()).collect();
    assert_eq!(applications, ["ISM"]);
}

/// #3229: a file with a proxy object in the 2010 layout (as the DWG bridge brings it from a 2010
/// DWG), with its class and a dictionary entry.
/// A 2010 DXF with one proxy object (dictionary entry WIDGETS) whose string stream is `strings`
/// long (group 162).
fn proxy_2010_file(strings: &str) -> Vec<u8> {
    let text = String::from_utf8(write(&Drawing::new_metric(), "p.dxf").unwrap()).unwrap();
    let mut pairs = dxf_pairs(&text);
    let p = |c: &str, v: &str| (c.to_string(), v.to_string());
    let classes = pairs.iter().position(|q| q.0 == "2" && q.1 == "CLASSES").unwrap() + 1;
    pairs.splice(
        classes..classes,
        [p("0", "CLASS"), p("1", "WIDGETX"), p("2", "AcDbWidgetX"), p("3", "ObjectDBX Classes"), p("90", "4095"), p("280", "1"), p("281", "0")],
    );
    let objects = pairs.iter().position(|q| q.0 == "2" && q.1 == "OBJECTS").unwrap();
    let nod = objects + 1;
    let after = nod + pairs[nod..].iter().position(|q| q.0 == "281").unwrap() + 1;
    pairs.splice(after..after, [p("3", "WIDGETS"), p("350", "AAA1")]);
    let nod_handle = pairs[nod + 1].1.clone();
    let proxy = [
        p("0", "ACAD_PROXY_OBJECT"),
        p("5", "AAA1"),
        p("330", &nod_handle),
        p("100", "AcDbProxyObject"),
        p("90", "499"),
        p("91", "500"),
        p("95", "393245"),
        p("70", "0"),
        p("162", strings),
        p("161", "303"),
        p("310", "00FF"),
        p("94", "0"),
    ];
    let end = objects + pairs[objects..].iter().position(|q| q.0 == "0" && q.1 == "ENDSEC").unwrap();
    pairs.splice(end..end, proxy);
    pairs.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect::<String>().into_bytes()
}

#[test]
fn proxies_take_the_layout_of_the_version_written() {
    let d = read(&proxy_2010_file("0"), "p.dxf").unwrap();
    let own = |version: Version| {
        let text = String::from_utf8(write_with(&d, "out.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap()).unwrap();
        let pairs = dxf_pairs(&text);
        let recs = dxf_records(&pairs, "ACAD_PROXY_OBJECT");
        let r = recs.first().expect("the proxy is kept");
        r.iter().skip_while(|q| q.1 != "AcDbProxyObject").skip(1).map(|q| q.0.clone()).collect::<Vec<_>>().join(" ")
    };
    // R2000: no 161/162 (ODA and BricsCAD refused the file), the data size is 93.
    assert_eq!(own(Version::R2000), "90 91 95 70 93 310 94");
    assert_eq!(own(Version::R2007), "90 91 95 70 96 93 310 94");
    assert_eq!(own(Version::R2010), "90 91 95 70 162 160 161 310 94");
    assert_eq!(own(Version::R2018), "90 91 71 97 70 162 160 161 310 94");
}

#[test]
fn a_proxy_with_a_string_stream_is_left_out_before_2007() {
    // Before 2007 a proxy's strings are part of its data: a separate stream has no form there.
    // The proxy and its dictionary entry are left out rather than written with half its data.
    let d = read(&proxy_2010_file("10"), "p.dxf").unwrap();
    assert_eq!(cadcraft_doc::foreign::proxies_dropped_before_2007(&d), [("ACAD_PROXY_OBJECT".to_string(), 1)].into_iter().collect());
    let pairs = |version: Version| {
        let text = String::from_utf8(write_with(&d, "out.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap()).unwrap();
        dxf_pairs(&text)
    };
    let entry = |p: &[(String, String)]| p.iter().any(|q| q.0 == "3" && q.1 == "WIDGETS");
    for version in [Version::R2000, Version::R2004] {
        let p = pairs(version);
        assert!(dxf_records(&p, "ACAD_PROXY_OBJECT").is_empty(), "{version:?}");
        assert!(!entry(&p), "{version:?}: the dictionary entry goes with it");
    }
    // From 2007 it is kept, with its string stream and its dictionary entry.
    let p = pairs(Version::R2007);
    let recs = dxf_records(&p, "ACAD_PROXY_OBJECT");
    assert_eq!(recs.first().and_then(|r| group(r, "96")), Some("10"));
    assert!(entry(&p));
}

/// #3229 review: the loss a DXF before 2007 reports is what the writer leaves out for the string
/// stream alone. A proxy no version writes (its class number names no class) is not counted, and
/// the objects a dropped proxy owns (its extension dictionary and the XRECORD in it) are.
#[test]
fn proxies_lost_counts_what_the_string_stream_takes_with_it() {
    let lost = |d: &Drawing, v| crate::proxies_lost(d, v);
    // The records of the file written at `version` (the file gives kept objects new handles).
    let written = |d: &Drawing, version: Version| {
        let text = String::from_utf8(write_with(d, "out.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap()).unwrap();
        dxf_pairs(&text)
    };
    // Its class isn't written: every version leaves it out, so 2007 would not keep it either.
    let text = String::from_utf8(proxy_2010_file("10")).unwrap();
    assert_eq!(text.matches("\n91\n500\n").count(), 1, "the proxy's class number");
    let orphan = read(text.replacen("\n91\n500\n", "\n91\n777\n", 1).as_bytes(), "p.dxf").unwrap();
    assert!(!cadcraft_doc::foreign::proxies_dropped_before_2007(&orphan).is_empty(), "the proxy itself is counted");
    assert!(dxf_records(&written(&orphan, Version::R2007), "ACAD_PROXY_OBJECT").is_empty(), "no version writes it");
    assert_eq!(lost(&orphan, Version::R2000), std::collections::BTreeMap::new());
    // With an extension dictionary holding an XRECORD: all three go before 2007.
    let mut p = dxf_pairs(&text);
    let at = p.iter().position(|q| q.0 == "5" && q.1 == "AAA1").unwrap() + 1;
    let g = |c: &str, v: &str| (c.to_string(), v.to_string());
    p.splice(at..at, [g("102", "{ACAD_XDICTIONARY"), g("360", "BBB1"), g("102", "}")]);
    // The proxy is the last object: its owned objects go after it.
    let objects_end = at + p[at..].iter().position(|q| q.0 == "0" && q.1 == "ENDSEC").unwrap();
    p.splice(
        objects_end..objects_end,
        [
            g("0", "DICTIONARY"),
            g("5", "BBB1"),
            g("330", "AAA1"),
            g("100", "AcDbDictionary"),
            g("280", "1"),
            g("281", "1"),
            g("3", "WIDGETDATA"),
            g("350", "CCC1"),
            g("0", "XRECORD"),
            g("5", "CCC1"),
            g("330", "BBB1"),
            g("100", "AcDbXrecord"),
            g("280", "1"),
            g("1", "kept with the widget"),
        ],
    );
    let bytes: Vec<u8> = p.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect::<String>().into_bytes();
    let d = read(&bytes, "p.dxf").unwrap();
    let held = |version| {
        let p = written(&d, version);
        let xrecord = dxf_records(&p, "XRECORD").iter().any(|r| group(r, "1") == Some("kept with the widget"));
        let dictionary = p.iter().any(|q| q.0 == "3" && q.1 == "WIDGETDATA");
        (dxf_records(&p, "ACAD_PROXY_OBJECT").len(), dictionary, xrecord)
    };
    assert_eq!(held(Version::R2007), (1, true, true), "2007 keeps all three");
    assert_eq!(held(Version::R2000), (0, false, false), "R2000 keeps none");
    let want: std::collections::BTreeMap<String, usize> =
        [("ACAD_PROXY_OBJECT", 1), ("DICTIONARY", 1), ("XRECORD", 1)].into_iter().map(|(k, n)| (k.to_string(), n)).collect();
    assert_eq!(lost(&d, Version::R2000), want);
    assert_eq!(lost(&d, Version::R2004), want);
    assert_eq!(lost(&d, Version::R2007), std::collections::BTreeMap::new());
}

#[test]
fn proxies_keep_their_class_when_classes_are_rewritten() {
    let d = read(&proxy_file(), "p.dxf").unwrap();
    let text = String::from_utf8(write(&d, "out.dxf").unwrap()).unwrap();
    let pairs = dxf_pairs(&text);
    let classes: Vec<String> = dxf_records(&pairs, "CLASS").iter().map(|r| group(r, "1").unwrap().to_string()).collect();
    let class_of = |n: &str| classes.get(n.parse::<usize>().unwrap() - 500).cloned();
    // The proxy's own 91 (after its subclass marker); the application group's stays as it was.
    let own_91 = |r: &[(String, String)]| r.iter().skip_while(|q| q.1 != "AcDbProxyObject").find(|q| q.0 == "91").map(|q| q.1.clone()).unwrap();
    let objects: Vec<(String, Option<String>)> =
        dxf_records(&pairs, "ACAD_PROXY_OBJECT").iter().map(|r| (group(r, "310").unwrap().to_string(), class_of(&own_91(r)))).collect();
    assert!(dxf_records(&pairs, "ACAD_PROXY_OBJECT").iter().all(|r| group(r, "91") == Some("7")), "the application's 91 changed");
    assert_eq!(
        objects,
        [("AA".to_string(), Some("VISUALSTYLE".to_string())), ("BB".to_string(), Some("WIDGETX".to_string()))],
        "classes {classes:?}"
    );
    let entities: Vec<Option<String>> = dxf_records(&pairs, "ACAD_PROXY_ENTITY").iter().map(|r| class_of(group(r, "91").unwrap())).collect();
    assert_eq!(entities, [Some("WIDGETX".to_string())]);
    // The proxy whose number named no class is gone, with its dictionary entry.
    assert!(!text.contains("\nStray\n"));
    // And it stays so through another save.
    let again = String::from_utf8(write(&read(text.as_bytes(), "out.dxf").unwrap(), "again.dxf").unwrap()).unwrap();
    let pairs = dxf_pairs(&again);
    let classes: Vec<String> = dxf_records(&pairs, "CLASS").iter().map(|r| group(r, "1").unwrap().to_string()).collect();
    let names: Vec<String> =
        dxf_records(&pairs, "ACAD_PROXY_OBJECT").iter().map(|r| classes[own_91(r).parse::<usize>().unwrap() - 500].clone()).collect();
    assert_eq!(names, ["VISUALSTYLE", "WIDGETX"]);
}

/// The proxies of [`proxy_file`] keep their classes in a DWG too. A proxy names its class by
/// number, 500 plus the class's place in the CLASSES the file lists; acadrust numbers the classes
/// it writes in its own order (its default classes first), so the DXF's numbers named other
/// classes there: a 2018 drawing's piping proxies came out as LARGE_RADIAL_DIMENSION and
/// SECTIONOBJECT, and the ODA File Converter refused the file ("AcDbProxyObject can't be cast to
/// AcDbBlockTableRecord"). A DWG before 2013 leaves them out (acadrust writes no class for them).
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn proxies_keep_their_class_in_dwg() {
    use acadrust::entities::{EntityType, ExtendedEntityData};
    use acadrust::objects::ObjectType;
    crate::dwg_worker::allow_in_process();
    let d = read(&proxy_file(), "p.dxf").unwrap();
    for version in [Version::R2018, Version::R2013, Version::R2010, Version::R2004] {
        let dwg = write_with(&d, "p.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
        let doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
        let class_of = |id: i32| doc.classes.iter().find(|c| i32::from(c.class_number) == id).map(|c| c.dxf_name.clone());
        let mut objects: Vec<Option<String>> = doc
            .objects
            .values()
            .filter_map(|o| match o {
                ObjectType::ProxyObject(p) => Some(class_of(p.class_id)),
                _ => None,
            })
            .collect();
        objects.sort();
        // Before 2013 acadrust writes no class for a proxy, so the DWG leaves the proxies out.
        let legacy = version < Version::R2013;
        let expected = if legacy { vec![] } else { vec![Some("VISUALSTYLE".to_string()), Some("WIDGETX".to_string())] };
        assert_eq!(objects, expected, "{version:?}: proxy objects");
        let entities: Vec<Option<String>> = doc
            .entities()
            .filter_map(|e| match e {
                EntityType::Extended(x) => match &x.data {
                    ExtendedEntityData::Proxy(p) => Some(class_of(p.class_id)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let expected = if legacy { vec![] } else { vec![Some("WIDGETX".to_string())] };
        assert_eq!(entities, expected, "{version:?}: proxy entity");
    }
}

/// An ASCII DXF given to the DWG conversion directly, with a proxy whose number names no class of
/// its CLASSES ([`proxy_file`]'s "Stray", 537): kept with that number it would name some other
/// class of the DWG, so the DWG leaves it out, as CADCraft's own save does, and keeps the proxies
/// whose classes it can name.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_proxy_whose_class_is_unknown_is_left_out_of_the_dwg() {
    use acadrust::entities::{EntityType, ExtendedEntityData};
    use acadrust::objects::ObjectType;
    let dwg = craft_dwg::dxf_to_dwg_as(&proxy_file(), "AC1032").unwrap();
    let doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
    let class_of = |id: i32| doc.classes.iter().find(|c| i32::from(c.class_number) == id).map(|c| c.dxf_name.clone());
    let mut objects: Vec<Option<String>> = doc
        .objects
        .values()
        .filter_map(|o| match o {
            ObjectType::ProxyObject(p) => Some(class_of(p.class_id)),
            _ => None,
        })
        .collect();
    objects.sort();
    assert_eq!(objects, [Some("VISUALSTYLE".to_string()), Some("WIDGETX".to_string())]);
    let entities: Vec<Option<String>> = doc
        .entities()
        .filter_map(|e| match e {
            EntityType::Extended(x) => match &x.data {
                ExtendedEntityData::Proxy(p) => Some(class_of(p.class_id)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(entities, [Some("WIDGETX".to_string())]);
}

/// What the DWG writer reports it left out counts the proxy it can't name, so a save's loss
/// report has it with the other records the DWG doesn't keep.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_proxy_left_out_of_the_dwg_is_counted_as_unwritten() {
    let (_, unwritten) = craft_dwg::dxf_to_dwg_noted(&proxy_file(), "AC1032").unwrap();
    assert_eq!(unwritten, [("ACAD_PROXY_OBJECT".to_string(), 1)].into_iter().collect());
    let d = read(&proxy_file(), "p.dxf").unwrap();
    let binary = write_with(&d, "p.dxf", &SaveOptions { version: Some(Version::R2018), binary: true }).unwrap();
    let (_, unwritten) = craft_dwg::dxf_to_dwg_noted(&binary, "AC1032").unwrap();
    // CADCraft's own save already left the stray proxy out; the binary DXF's other three go.
    assert_eq!(unwritten, [("ACAD_PROXY_ENTITY".to_string(), 1), ("ACAD_PROXY_OBJECT".to_string(), 2)].into_iter().collect());
}

/// A binary DXF given to the DWG conversion directly: its CLASSES aren't read, so the proxies'
/// numbers can't be mapped to the DWG's classes. Kept as they were, they named other classes
/// (the ODA refuses such a file), so the DWG leaves them out, as a pre-2013 DWG does, and the
/// rest of the drawing is written.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_binary_dxf_leaves_its_proxies_out_of_the_dwg() {
    use acadrust::entities::{EntityType, ExtendedEntityData};
    use acadrust::objects::ObjectType;
    let d = read(&proxy_file(), "p.dxf").unwrap();
    let binary = write_with(&d, "p.dxf", &SaveOptions { version: Some(Version::R2018), binary: true }).unwrap();
    assert!(binary.starts_with(b"AutoCAD Binary DXF"));
    let dwg = craft_dwg::dxf_to_dwg_as(&binary, "AC1032").unwrap();
    let doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg)).read().unwrap();
    let proxies = doc.objects.values().filter(|o| matches!(o, ObjectType::ProxyObject(_))).count()
        + doc.entities().filter(|e| matches!(e, EntityType::Extended(x) if matches!(x.data, ExtendedEntityData::Proxy(_)))).count();
    assert_eq!(proxies, 0, "no proxy with an unmapped class number");
    assert!(doc.layers.get("0").is_some(), "the drawing itself is written");
}

/// A name that isn't valid Unicode still picks its format by extension.
#[cfg(unix)]
#[test]
fn non_unicode_names_pick_the_format_by_extension() {
    use std::os::unix::ffi::OsStringExt as _;
    crate::dwg_worker::allow_in_process();
    let name = |ext: &str| std::path::PathBuf::from(std::ffi::OsString::from_vec([b"caf\xe9.".as_slice(), ext.as_bytes()].concat()));
    assert!(is_image(name("png")) && !is_image(name("dxf")));
    let d = sample();
    let bytes = write(&d, name("dxf")).unwrap();
    assert!(read(&bytes, name("dxf")).is_ok());
    assert!(write(&d, name("png")).unwrap().starts_with(b"\x89PNG"));
    assert!(write(&d, name("dwt")).is_ok(), "a template is written as DWG");
}

/// A solid or gradient HATCH goes from its pattern type (76) straight to its seed points (98), as
/// AutoCAD 2024 writes it, even one read with an angle, scale and double flag: AutoCAD 2024 refuses
/// a file whose solid HATCH has any of 52, 41 or 77 there ("Error: expected group code 98", the
/// whole drawing discarded; measured). A pattern fill keeps all three.
#[test]
fn solid_and_gradient_hatches_have_no_pattern_groups() {
    let src = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n5\n40\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n2\nSOLID\n70\n1\n71\n0\n\
91\n1\n92\n2\n72\n0\n73\n1\n93\n4\n10\n0\n20\n0\n10\n40\n20\n0\n10\n40\n20\n40\n10\n0\n20\n40\n97\n0\n\
75\n0\n76\n1\n52\n30\n41\n2\n77\n0\n98\n0\n0\nENDSEC\n0\nEOF\n";
    let (mut d, _) = gradient_sample();
    for e in read_dxf(src.as_bytes()).unwrap().model.iter() {
        d.add(&Space::Model, e.common.clone(), e.kind.clone()).unwrap();
    }
    let mut pattern = hatches(&d)[0].clone();
    (pattern.pattern, pattern.solid, pattern.gradient, pattern.angle, pattern.scale) = ("ANSI31".into(), false, None, 30f64.to_radians(), 2.0);
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(pattern)).unwrap();
    let out = write_dxf(&d);
    let pairs = dxf_pairs(&out);
    let records = dxf_records(&pairs, "HATCH");
    let (solid, pattern): (Vec<&[(String, String)]>, Vec<_>) = records.into_iter().partition(|h| group(h, "70") == Some("1"));
    assert_eq!((solid.len(), pattern.len()), (4, 1), "three from the sample, one read");
    for h in solid {
        let after = h.iter().position(|p| p.0 == "76").and_then(|k| h.get(k + 1)).map(|p| p.0.as_str());
        assert_eq!(after, Some("98"), "{h:?}");
        for code in ["52", "41", "77", "78"] {
            assert_eq!(group(h, code), None, "group {code}: {h:?}");
        }
    }
    let h = pattern[0];
    let f = |code: &str| group(h, code).and_then(|v| v.parse::<f64>().ok());
    assert!(f("52").is_some_and(|a| (a - 30.0).abs() < 1e-9), "{h:?}");
    assert!(f("41").is_some_and(|s| (s - 2.0).abs() < 1e-12), "{h:?}");
    assert_eq!(group(h, "77"), Some("0"), "{h:?}");
    assert!(group(h, "78").is_some(), "{h:?}");
}

/// A layer state of CADCraft's own record from before states had a mask, a current layer and a
/// description (its JSON holds only the name and the layers) restores every property and names no
/// current layer.
#[test]
fn a_layer_state_saved_before_masks_restores_everything() {
    let states = crate::dxf_ext::parse_layer_states(r#"{"version":1,"states":[{"name":"S","layers":[]}]}"#).unwrap();
    let got: Vec<(&str, u32, &str, &str)> = states.iter().map(|s| (s.name.as_str(), s.mask, s.current.as_str(), s.description.as_str())).collect();
    assert_eq!(got, [("S", LayerState::ALL, "", "")]);
}

/// The value of group `code` in `tags`.
fn tag_text(tags: &[craft_dxf::Tag], code: i32) -> Option<String> {
    tags.iter().find(|t| t.code == code).map(craft_dxf::Tag::str)
}

/// An INSERT with two attributes, for the records written after it (#1660).
fn insert_with_attribs() -> (Drawing, Handle) {
    let text = |value: &str| Text {
        insert: Vec3::new(1.0, 2.0, 0.0),
        align_pt: None,
        height: 2.5,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let attrib = |tag: &str, value: &str| Attrib {
        tag: tag.into(),
        text: text(value),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: AttribProps::default(),
        multiline: None,
        modes: AttribModes::default(),
    };
    let mut d = Drawing::new_metric();
    let insert =
        Insert { block: "B".into(), insert: Vec3::new(10.0, 10.0, 0.0), attribs: vec![attrib("T1", "A1"), attrib("T2", "A2")], ..Insert::default() };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).expect("add");
    (d, h)
}

#[test]
fn an_inserts_records_are_read_one_at_a_time() {
    let (mut d, h) = insert_with_attribs();
    let e = d.entity(h).expect("the reference");
    // The reference's own list is its record, with no attribute in it.
    let (kind, own) = entity_groups(&d, e);
    assert_eq!(kind, "INSERT");
    assert_eq!(tag_text(&own, 66).as_deref(), Some("1"));
    // The records after it: each attribute, then the SEQEND.
    let first = entity_sub_record(&d, e, 0).expect("the first attribute");
    assert_eq!(first.0, "ATTRIB");
    assert_eq!((tag_text(&first.1, 2).as_deref(), tag_text(&first.1, 1).as_deref()), (Some("T1"), Some("A1")));
    assert_eq!(tag_text(&first.1, 10).as_deref(), Some("1.0"), "its place is written as for the file");
    let second = entity_sub_record(&d, e, 1).expect("the second attribute");
    assert_eq!((tag_text(&second.1, 2).as_deref(), tag_text(&second.1, 1).as_deref()), (Some("T2"), Some("A2")));
    let seqend = entity_sub_record(&d, e, 2).expect("the SEQEND");
    assert_eq!(seqend.0, "SEQEND");
    assert!(entity_sub_record(&d, e, 3).is_none(), "past the last record");
    // They have no handle or owner of their own in the drawing: their names are LISP's.
    for tags in [&first.1, &second.1, &seqend.1] {
        assert!(tags.iter().all(|t| t.code != 5 && t.code != 330), "{tags:?}");
    }
    // An entity with no records after it has none, at any index.
    let line = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })).expect("line");
    let e = d.entity(line).expect("the line");
    assert!(entity_sub_record(&d, e, 0).is_none());
}

#[test]
fn an_attributes_value_reads_as_lisp_text() {
    let (mut d, h) = insert_with_attribs();
    // A caret is written `^ ` and read back as the caret LISP typed: what `entget` lists is
    // what `entmod` takes again.
    d.modify_entity(h, |e| {
        if let EntityKind::Insert(i) = &mut e.kind
            && let Some(a) = i.attribs.first_mut()
        {
            a.text.value = "10^2".into();
        }
    })
    .expect("modify");
    let e = d.entity(h).expect("the reference");
    let (_, tags) = entity_sub_record(&d, e, 0).expect("the first attribute");
    assert_eq!(tag_text(&tags, 1).as_deref(), Some("10^2"));
}

/// Reading every attribute of one reference examines the block definition once, and an edit of
/// the definition once more.
#[test]
fn reading_attributes_scans_the_definition_once() {
    const M: usize = 32;
    let tags: Vec<String> = (0..M).map(|i| format!("T{i}")).collect();
    let mut d = Drawing::new_metric();
    let h = add_attributed(&mut d, "B", 1, &tags, "WALLS");
    crate::dxf_write::reset_attdef_definition_visits();
    let e = d.entity(h).expect("the reference").clone();
    for i in 0..M {
        let (kind, tags) = entity_sub_record(&d, &e, i).expect("attribute");
        assert_eq!(kind, "ATTRIB");
        assert_eq!(tag_text(&tags, 8).as_deref(), Some("WALLS"));
    }
    assert_eq!(crate::dxf_write::attdef_definition_visits(), M as u64, "one pass over the definition, not one scan per attribute");
    // An edit of the definition is read on the next read, with one more pass.
    set_attdef_layer(&mut d, "B", "DOOR");
    let before = crate::dxf_write::attdef_definition_visits();
    assert_eq!(read_attrib_layer(&d, h).as_deref(), Some("DOOR"));
    assert_eq!(crate::dxf_write::attdef_definition_visits() - before, M as u64, "the edit builds the index once");
}

/// An attribute with value V and `tag`, for the definition tests below.
fn plain_attrib(tag: &str) -> Attrib {
    Attrib {
        tag: tag.into(),
        text: Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 1.0,
            value: "V".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: HAlign::Left,
            valign: VAlign::Baseline,
            backwards: false,
            upside_down: false,
        },
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: AttribProps::default(),
        multiline: None,
        modes: AttribModes::default(),
    }
}

/// Block `name` with an ATTDEF per tag on `layer`, its handles from `first` up, and a reference
/// to it with the same attributes. The reference's handle.
fn add_attributed(d: &mut Drawing, name: &str, first: u64, tags: &[String], layer: &str) -> Handle {
    let mut block = Block::new(name);
    for (i, tag) in tags.iter().enumerate() {
        let mut e = Entity::new(Handle(first + i as u64), EntityKind::AttDef(plain_attrib(tag)));
        e.common.layer = layer.into();
        block.entities.push(e);
    }
    d.blocks.insert(name.into(), std::sync::Arc::new(block));
    let insert = Insert { block: name.into(), attribs: tags.iter().map(|t| plain_attrib(t)).collect(), ..Insert::default() };
    d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).expect("add")
}

/// Block `name`'s first ATTDEF moved to `layer`: one edit of the definition's store.
fn set_attdef_layer(d: &mut Drawing, name: &str, layer: &str) {
    let b = std::sync::Arc::make_mut(d.blocks.get_mut(name).expect("block"));
    let h = b.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).map(|e| e.handle).expect("an ATTDEF");
    assert!(b.entities.modify(h, |e| e.common.layer = layer.into()));
}

/// Block B with ATTDEF T on layer BASE and ATTDEF U on layer DOOR, and a reference to it with
/// both attributes. The reference's handle.
fn add_on_two_layers(d: &mut Drawing) -> Handle {
    let h = add_attributed(d, "B", 1, &["T".to_string(), "U".to_string()], "DOOR");
    set_attdef_layer(d, "B", "BASE");
    h
}

/// Block `name`'s ATTDEFs given `tags` in their order, so a tag can pass to another ATTDEF's
/// handle: one edit of the definition's store for each ATTDEF.
fn set_attdef_tags(d: &mut Drawing, name: &str, tags: &[&str]) {
    let b = std::sync::Arc::make_mut(d.blocks.get_mut(name).expect("block"));
    let handles: Vec<Handle> = b.entities.iter().filter(|e| matches!(e.kind, EntityKind::AttDef(_))).map(|e| e.handle).collect();
    assert_eq!(handles.len(), tags.len(), "a tag for each ATTDEF");
    for (h, tag) in handles.into_iter().zip(tags) {
        assert!(b.entities.modify(h, |e| {
            if let EntityKind::AttDef(ad) = &mut e.kind {
                ad.tag = (*tag).into();
            }
        }));
    }
}

/// The layer reference `h`'s first ATTRIB record is read on.
fn read_attrib_layer(d: &Drawing, h: Handle) -> Option<String> {
    let e = d.entity(h)?;
    let (_, tags) = entity_sub_record(d, e, 0)?;
    tag_text(&tags, 8)
}

/// The layer the first ATTRIB of `d`'s DXF is written on.
fn written_attrib_layer(d: &Drawing) -> Option<String> {
    let text = write_dxf(d);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.windows(2).position(|w| w == ["0", "ATTRIB"])?;
    let pairs = lines.get(at + 2..)?.chunks(2);
    pairs.take_while(|p| p.first() != Some(&"0")).find(|p| p.first() == Some(&"8")).and_then(|p| p.get(1)).map(|s| s.to_string())
}

/// Two copies of one drawing, each with its definition edited: each reads and writes its own
/// definition's properties, whichever was read first. T stays with the first ATTDEF in one copy
/// and passes to the second in the other, so an index kept from one copy names the wrong ATTDEF
/// in the other.
#[test]
fn copies_edited_apart_read_their_own_definitions() {
    let mut d = Drawing::new_metric();
    let h = add_on_two_layers(&mut d);
    let (mut a, mut b) = (d.clone(), d.clone());
    set_attdef_layer(&mut a, "B", "WALLS");
    set_attdef_tags(&mut b, "B", &["U", "T"]);
    assert_eq!(read_attrib_layer(&a, h).as_deref(), Some("WALLS"));
    assert_eq!(read_attrib_layer(&b, h).as_deref(), Some("DOOR"), "the other copy's edit is its own");
    assert_eq!(written_attrib_layer(&b).as_deref(), Some("DOOR"));
    assert_eq!(written_attrib_layer(&a).as_deref(), Some("WALLS"));
    assert_eq!(read_attrib_layer(&d, h).as_deref(), Some("BASE"), "the drawing both came from is unchanged");
}

/// Undo back to a state, then a different edit of the definition: the edit that was undone is
/// not read or written again. The second edit passes T to the other ATTDEF, so the index of
/// the undone edit names the wrong one.
#[test]
fn an_edit_after_undo_reads_its_own_definition() {
    let mut d = Drawing::new_metric();
    let h = add_on_two_layers(&mut d);
    let mut undone = d.clone();
    set_attdef_layer(&mut undone, "B", "WALLS");
    assert_eq!(read_attrib_layer(&undone, h).as_deref(), Some("WALLS"));
    // Undo: the drawing before the edit, then another edit, read nothing in between.
    let mut redone = d.clone();
    set_attdef_tags(&mut redone, "B", &["U", "T"]);
    assert_eq!(written_attrib_layer(&redone).as_deref(), Some("DOOR"));
    assert_eq!(read_attrib_layer(&redone, h).as_deref(), Some("DOOR"));
}

/// Reads that alternate between two references of two blocks examine each definition once.
#[test]
fn alternating_definitions_are_each_indexed_once() {
    const M: usize = 64;
    let tags: Vec<String> = (0..M).map(|i| format!("T{i}")).collect();
    let mut d = Drawing::new_metric();
    let first = add_attributed(&mut d, "B1", 1, &tags, "ONE");
    let second = add_attributed(&mut d, "B2", 1 + M as u64, &tags, "TWO");
    let (first, second) = (d.entity(first).expect("first").clone(), d.entity(second).expect("second").clone());
    crate::dxf_write::reset_attdef_definition_visits();
    for i in 0..M {
        for (e, layer) in [(&first, "ONE"), (&second, "TWO")] {
            let (_, tags) = entity_sub_record(&d, e, i).expect("attribute");
            assert_eq!(tag_text(&tags, 8).as_deref(), Some(layer));
        }
    }
    assert_eq!(crate::dxf_write::attdef_definition_visits(), 2 * M as u64, "each definition is read once, not once per read");
}

/// Of two ATTDEFs whose tags differ only in case, the first is the attribute's definition.
#[test]
fn the_first_definition_of_a_tag_in_any_case_is_used() {
    let mut block = Block::new("C");
    for (i, (tag, layer)) in [("t", "FIRST"), ("T", "SECOND")].into_iter().enumerate() {
        let mut e = Entity::new(Handle(i as u64 + 1), EntityKind::AttDef(plain_attrib(tag)));
        e.common.layer = layer.into();
        block.entities.push(e);
    }
    let mut d = Drawing::new_metric();
    d.blocks.insert("C".into(), std::sync::Arc::new(block));
    let insert = Insert { block: "C".into(), attribs: vec![plain_attrib("T")], ..Insert::default() };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).expect("add");
    assert_eq!(read_attrib_layer(&d, h).as_deref(), Some("FIRST"));
}

/// A definition with more distinct tags than the index may store (`1 << 18`) is not cached.
/// The first read builds and drops one bounded index and remembers the state; later reads go
/// straight to one scan that stops at the first match. The first ATTDEF of the tag still wins,
/// in any case.
#[test]
fn an_oversized_definition_is_not_indexed() {
    const LIMIT: usize = 1 << 18;
    // One extra distinct tag past the budget, plus a second ATTDEF of the first tag in
    // another case, so the first match is not the only entity of that tag.
    let mut tags = Vec::with_capacity(LIMIT + 2);
    tags.push("Ab".to_string());
    tags.push("AB".to_string());
    for i in 0..LIMIT {
        tags.push(format!("U{i}"));
    }
    let mut block = Block::new("HUGE");
    for (i, tag) in tags.iter().enumerate() {
        let layer = if i == 0 { "FIRST" } else { "SECOND" };
        let mut e = Entity::new(Handle(i as u64 + 1), EntityKind::AttDef(plain_attrib(tag)));
        e.common.layer = layer.into();
        block.entities.push(e);
    }
    let mut d = Drawing::new_metric();
    d.blocks.insert("HUGE".into(), std::sync::Arc::new(block));
    let insert = Insert { block: "HUGE".into(), attribs: vec![plain_attrib("ab")], ..Insert::default() };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).expect("add");
    crate::dxf_write::reset_attdef_definition_visits();
    assert_eq!(read_attrib_layer(&d, h).as_deref(), Some("FIRST"));
    let first = crate::dxf_write::attdef_definition_visits();
    assert_eq!(read_attrib_layer(&d, h).as_deref(), Some("FIRST"));
    let second = crate::dxf_write::attdef_definition_visits() - first;
    // The failed index walks every entity (the last tag is the one past the budget), then
    // the scan reads the first entity, where the tag matches.
    assert_eq!(first, (LIMIT as u64) + 3, "one bounded pass, then the first match");
    assert_eq!(second, 1, "the state is remembered as too large: the next read scans to the first match only");
}

/// An attribute whose ATTDEF lies past the index budget, at the end of an oversized definition,
/// still reads and writes that definition's properties: the scan for a definition past the
/// budget covers all of it.
#[test]
fn a_definition_past_the_index_budget_matches_its_last_tag() {
    const LIMIT: usize = 1 << 18;
    let mut block = Block::new("HUGE");
    for i in 0..=LIMIT {
        let mut e = Entity::new(Handle(i as u64 + 1), EntityKind::AttDef(plain_attrib(&format!("U{i}"))));
        e.common.layer = if i == LIMIT { "LAST".into() } else { "OTHER".into() };
        block.entities.push(e);
    }
    let mut d = Drawing::new_metric();
    d.blocks.insert("HUGE".into(), std::sync::Arc::new(block));
    let insert = Insert { block: "HUGE".into(), attribs: vec![plain_attrib(&format!("u{LIMIT}"))], ..Insert::default() };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).expect("add");
    assert_eq!(read_attrib_layer(&d, h).as_deref(), Some("LAST"), "entget reads the matching definition");
    assert_eq!(written_attrib_layer(&d).as_deref(), Some("LAST"), "the written ATTRIB keeps the definition's layer");
}

/// When two records name the same handle, the entity of that handle keeps the first non-empty
/// xdata among them, as one record after the other gave it: with the records read on several
/// threads (thousands of them), a duplicate after an entity with xdata leaves it alone, and one
/// after an entity without gives it its own.
#[test]
fn duplicate_handles_keep_the_first_non_empty_xdata() {
    let count = 3000;
    // Every seventh record repeats the handle of the one before it, with its own xdata. Of the
    // records before a repeat, every other one has xdata of its own and every other one none.
    let handle = |i: usize| if i.is_multiple_of(7) { i - 1 } else { i };
    let xdata = |i: usize| match (i % 7, (i + 1) % 14) {
        (0, _) => Some(format!("DUP{i}")),
        (6, 7) => None,
        _ => Some(format!("ORIG{i}")),
    };
    let mut text = String::from("0\nSECTION\n2\nENTITIES\n");
    for i in 1..=count {
        text += &format!("0\nLINE\n5\n{:X}\n8\n0\n10\n{i}\n20\n0\n11\n{i}\n21\n1\n", handle(i) + 0x100);
        if let Some(v) = xdata(i) {
            text += &format!("1001\nAPP\n1000\n{v}\n");
        }
    }
    text += "0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(text.as_bytes()).unwrap();
    let kept = |h: usize| -> Option<String> {
        let e = d.model.get(cadcraft_doc::Handle(h as u64 + 0x100))?;
        e.common.xdata.iter().find(|t| t.code == 1000).map(|t| t.value.clone())
    };
    let (mut own, mut given) = (0, 0);
    for i in (1..=count).filter(|i| i % 7 != 0) {
        let expected = xdata(i).or_else(|| xdata(i + 1));
        assert_eq!(kept(i), expected, "handle of record {i}");
        if i % 7 == 6 {
            if xdata(i).is_some() { own += 1 } else { given += 1 }
        }
    }
    // Both cases come up, many times over.
    assert!(own > 100 && given > 100, "{own} {given}");
}

/// `$TILEMODE` is the tab a drawing was saved on: 0 for a layout, 1 for Model. It is written and
/// read back, in DXF and through the DWG bridge; a drawing that never had it opens on Model.
#[test]
fn tilemode_survives_a_dxf_and_a_dwg_round_trip() {
    crate::dwg_worker::allow_in_process();
    for (tilemode, expect) in [(Some(0), 0), (Some(1), 1), (None, 1)] {
        let mut d = sample();
        if let Some(t) = tilemode {
            d.header.set_i64("TILEMODE", t);
        }
        let dxf = write_dxf(&d);
        assert_eq!(dxf.contains("$TILEMODE"), tilemode.is_some(), "the DXF text, TILEMODE {tilemode:?}");
        assert_eq!(read_dxf(dxf.as_bytes()).unwrap().header.i64("TILEMODE", 1), expect, "DXF, TILEMODE {tilemode:?}");
        let dwg = write(&d, "t.dwg").unwrap();
        assert_eq!(read(&dwg, "t.dwg").unwrap().header.i64("TILEMODE", 1), expect, "DWG, TILEMODE {tilemode:?}");
    }
}

/// #4175: other applications' xdata on an ATTRIB is written back with the attribute: its
/// application, strings, integers and reals, and a handle group, in the file's order.
#[test]
fn attribute_keeps_its_xdata_on_save() {
    let xdata = "1001\nAPP\n1000\npin 3\n1070\n7\n1040\n2.5\n1005\n7FFF1\n";
    let text = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n2\n10\n0\n20\n0\n30\n0\n3\nB\n\
0\nATTDEF\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nx\n3\n\n2\nT\n70\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nINSERT\n5\n40\n8\n0\n66\n1\n2\nB\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n5\n2B0\n330\n40\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nv\n2\nT\n70\n0\n{xdata}0\nSEQEND\n5\n2B1\n330\n40\n8\n0\n0\nENDSEC\n0\nEOF\n"
    );
    let d = read_dxf(text.as_bytes()).unwrap();
    let saved = String::from_utf8(crate::write_with(&d, "x.dxf", &crate::SaveOptions::default()).unwrap()).unwrap();
    let lines: Vec<&str> = saved.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| Some((*c.first()?, *c.get(1)?))).collect();
    let at = pairs.iter().position(|p| *p == ("0", "ATTRIB")).expect("ATTRIB written");
    let record: Vec<(&str, &str)> = pairs[at + 1..].iter().take_while(|(c, _)| *c != "0").copied().collect();
    let app = record.iter().position(|p| *p == ("1001", "APP")).expect("the attribute's xdata");
    let kept: Vec<&str> = record[app..].iter().map(|(c, _)| *c).collect();
    let read: Vec<&str> = xdata.lines().step_by(2).collect();
    assert_eq!(kept, read, "its groups: {:?}", &record[app..]);
    assert!(record[app..].contains(&("1000", "pin 3")) && record[app..].contains(&("1070", "7")), "{record:?}");
}

/// An ATTRIB without an owner group (`330`) keeps its xdata on save too: it belongs to the
/// INSERT before it, which is the owner the attribute is written with.
#[test]
fn attribute_without_an_owner_keeps_its_xdata_on_save() {
    let text = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n2\n10\n0\n20\n0\n30\n0\n3\nB\n\
0\nATTDEF\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nx\n3\n\n2\nT\n70\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nINSERT\n5\n40\n8\n0\n66\n1\n2\nB\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n5\n2B0\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nv\n2\nT\n70\n0\n1001\nAPP\n1000\npin 3\n0\nSEQEND\n5\n2B1\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(text.as_bytes()).unwrap();
    let saved = String::from_utf8(crate::write_with(&d, "x.dxf", &crate::SaveOptions::default()).unwrap()).unwrap();
    let lines: Vec<&str> = saved.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| Some((*c.first()?, *c.get(1)?))).collect();
    let at = pairs.iter().position(|p| *p == ("0", "ATTRIB")).expect("ATTRIB written");
    let record: Vec<(&str, &str)> = pairs[at + 1..].iter().take_while(|(c, _)| *c != "0").copied().collect();
    assert!(record.contains(&("1001", "APP")) && record.contains(&("1000", "pin 3")), "{record:?}");
}

/// An ATTRIB belongs to the INSERT it follows, whatever its own owner group (`330`) says, so its
/// xdata stays with it rather than moving to the attribute of the reference the `330` names.
#[test]
fn attribute_keeps_its_xdata_when_its_owner_group_names_another_reference() {
    let text = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n2\n10\n0\n20\n0\n30\n0\n3\nB\n\
0\nATTDEF\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nx\n3\n\n2\nT\n70\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nINSERT\n5\n40\n8\n0\n66\n1\n2\nB\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n5\n2B0\n330\n41\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nfirst\n2\nT\n70\n0\n1001\nAPP\n1000\npin 3\n0\nSEQEND\n5\n2B1\n8\n0\n\
0\nINSERT\n5\n41\n8\n0\n66\n1\n2\nB\n10\n5\n20\n0\n30\n0\n\
0\nATTRIB\n5\n2B2\n330\n41\n8\n0\n10\n5\n20\n0\n30\n0\n40\n1\n1\nsecond\n2\nT\n70\n0\n0\nSEQEND\n5\n2B3\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(text.as_bytes()).unwrap();
    let saved = String::from_utf8(crate::write_with(&d, "x.dxf", &crate::SaveOptions::default()).unwrap()).unwrap();
    let lines: Vec<&str> = saved.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| Some((*c.first()?, *c.get(1)?))).collect();
    let attribs: Vec<Vec<(&str, &str)>> = pairs
        .iter()
        .enumerate()
        .filter(|(_, p)| **p == ("0", "ATTRIB"))
        .map(|(at, _)| pairs[at + 1..].iter().take_while(|(c, _)| *c != "0").copied().collect())
        .collect();
    let with_value = |v: &str| attribs.iter().find(|r| r.contains(&("1", v))).unwrap_or_else(|| panic!("ATTRIB {v} written"));
    assert!(with_value("first").contains(&("1001", "APP")), "first lost its xdata: {attribs:?}");
    assert!(!with_value("second").contains(&("1001", "APP")), "second took first's xdata: {attribs:?}");
}

/// A loop flagged as not closed may come first and carry source objects: skipping it consumes
/// its edges and its 97/330 groups, so the closed loop after it is read whole, with its own
/// source. Only bit 32 drops an open loop: 32 alone too; other flags (outermost 16, none) keep it.
#[test]
fn hatch_loop_not_closed_is_skipped_whole_wherever_it_is() {
    let line = |x0: f64, y0: f64, x1: f64, y1: f64| format!("72\n1\n10\n{x0}\n20\n{y0}\n11\n{x1}\n21\n{y1}\n");
    let square = |lo: f64, hi: f64| [line(lo, lo, hi, lo), line(hi, lo, hi, hi), line(hi, hi, lo, hi), line(lo, hi, lo, lo)].concat();
    let open = [line(10.0, 0.0, 10.0, 50.0), line(40.0, 30.0, 40.0, 20.0), line(30.0, 40.0, 30.0, 10.0)].concat();
    let hatch = |loops: &[(i32, String, &str)]| {
        let body: String =
            loops.iter().map(|(flags, edges, sources)| format!("92\n{flags}\n93\n{}\n{edges}{sources}", edges.matches("72\n").count())).collect();
        format!(
            "0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n1\n91\n{}\n{body}75\n0\n76\n1\n98\n0\n",
            loops.len()
        )
    };
    let read_hatches = |records: &[String]| {
        let text = format!("0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n", records.concat());
        let d = read(text.as_bytes(), "h.dxf").unwrap();
        // Extents and a display list of whatever was read never panic.
        let _ = d.extents(&Space::Model);
        let _ = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
        hatches(&d)
    };

    // The open loop first, with two source objects; then the closed one with its own.
    let h = read_hatches(&[hatch(&[(33, open.clone(), "97\n2\n330\n1A\n330\n1B\n"), (1, square(0.0, 1.0), "97\n1\n330\n2C\n")])]);
    assert_eq!(h[0].loops.len(), 1);
    let kept = &h[0].loops[0];
    let xy: Vec<(f64, f64)> = kept.vertices.iter().map(|v| (v.p.x, v.p.y)).collect();
    assert_eq!(xy, [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], "the closed loop, read whole");
    assert!(kept.outer);
    assert_eq!(kept.sources, [Handle(0x2C)], "its own source, none of the skipped loop's");

    // Nothing but open loops: no loops, and nothing panics.
    let h = read_hatches(&[hatch(&[(33, open.clone(), "97\n0\n")]), hatch(&[(32, open.clone(), "97\n0\n"), (32, open.clone(), "97\n0\n")])]);
    assert!(h.iter().all(|h| h.loops.is_empty()), "{h:?}");

    // Bit 32 alone drops a loop; 16 (outermost) and 0 keep theirs.
    let h = read_hatches(&[hatch(&[(32, open.clone(), "97\n0\n"), (16, square(2.0, 3.0), "97\n0\n"), (0, square(4.0, 5.0), "97\n0\n")])]);
    let firsts: Vec<f64> = h[0].loops.iter().map(|l| l.vertices[0].p.x).collect();
    assert_eq!(firsts, [2.0, 4.0]);
}

/// A loop flagged as not closed whose edges do meet (#4907) is read as a closed one: also when its
/// corners differ by rounding, its edges are out of order, turned around or curved, or it crosses
/// itself. One edge short, or running back along itself, it encloses nothing and is left out.
#[test]
fn hatch_loop_flagged_not_closed_is_kept_when_its_edges_meet() {
    let line = |x0: f64, y0: f64, x1: f64, y1: f64| format!("72\n1\n10\n{x0}\n20\n{y0}\n11\n{x1}\n21\n{y1}\n");
    let d = 1e-7;
    let sides = [line(0.0, 0.0, 2.0, d), line(2.0, 0.0, 2.0 + d, 1.0), line(2.0, 1.0, 0.0, 1.0 - d), line(0.0, 1.0, d, 0.0)];
    let mixed = [line(2.0, 1.0, 0.0, 1.0), line(0.0, 0.0, 2.0, 0.0), line(0.0, 0.0, 0.0, 1.0), line(2.0, 0.0, 2.0, 1.0)];
    // The left half of a circle of radius 1 as an elliptic edge, and its diameter.
    let half = ["72\n3\n10\n0\n20\n0\n11\n0\n21\n1\n40\n1\n50\n0\n51\n180\n73\n1\n".to_string(), line(0.0, -1.0, 0.0, 1.0)];
    let there_and_back = [line(0.0, 0.0, 2.0, 1.0), line(2.0, 1.0, 0.0, 0.0)];
    let half_circle = std::f64::consts::FRAC_PI_2;
    // A spline whose control points start and end at (0,0) and (2,2), and the curve at (1,0) and (2,1).
    let unclamped =
        "72\n4\n94\n2\n73\n0\n74\n0\n95\n6\n96\n3\n40\n0\n40\n1\n40\n2\n40\n3\n40\n4\n40\n5\n10\n0\n20\n0\n10\n2\n20\n0\n10\n2\n20\n2\n".to_string();
    let past_its_ends = [unclamped.clone(), line(2.0, 2.0, 0.0, 0.0)];
    let at_its_ends = [unclamped, line(2.0, 1.0, 1.0, 0.0)];
    // Two equal triangles, turning opposite ways: their signed areas cancel out.
    let bow_tie = [line(0.0, 0.0, 1.0, 1.0), line(1.0, 1.0, 1.0, 0.0), line(1.0, 0.0, 0.0, 1.0), line(0.0, 1.0, 0.0, 0.0)];
    // A spline from (0,0) to (1,2), with (1,0) and (0,1) between: that outline encloses as much on
    // each side of the line, the curve does not.
    let uneven = [
        "72\n4\n94\n2\n73\n0\n74\n0\n95\n7\n96\n4\n40\n0\n40\n1\n40\n2\n40\n3\n40\n4\n40\n5\n40\n6\n10\n-1\n20\n0\n10\n1\n20\n0\n10\n0\n20\n1\n10\n2\n20\n3\n".to_string(),
        line(1.0, 2.0, 0.0, 0.0),
    ];
    let bent = [line(0.0, 0.0, 1.0, 1.0), line(1.0, 1.0, 2.0, 0.0), line(2.0, 0.0, 1.0, 1.0), line(1.0, 1.0, 0.0, 0.0)];
    let arc = "72\n2\n10\n0\n20\n0\n40\n1\n50\n0\n51\n180\n73\n1\n".to_string();
    let arc_twice = [arc.clone(), arc];
    let spur = [line(0.0, 0.0, 2.0, 0.0), line(2.0, 0.0, 3.0, 0.0), line(3.0, 0.0, 2.0, 0.0), line(2.0, 0.0, 0.0, 2.0), line(0.0, 2.0, 0.0, 0.0)];
    // A curve from (0,0) to (10,0) that rises about a unit, with a control point of next to no
    // weight a million units away, and a line that starts half a unit from its end.
    let far_control = [
        "72\n4\n94\n2\n73\n1\n74\n0\n95\n6\n96\n3\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n42\n1\n10\n0\n20\n1000000\n42\n0.000001\n10\n10\n20\n0\n42\n1\n"
            .to_string(),
        line(10.0, 0.5, 0.0, 0.0),
    ];
    // Two curves between (0,0) and (2,0) with the same control points and different weights: the
    // lens between them. Read coarsely they are the same points.
    let rational = |weight: u8| {
        format!(
            "72\n4\n94\n2\n73\n1\n74\n0\n95\n6\n96\n3\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n42\n1\n10\n1\n20\n1\n42\n{weight}\n10\n2\n20\n0\n42\n1\n"
        )
    };
    let lens = [rational(1), rational(3)];
    // Three paths of three edges between (0,0) and (4,0), the top one also listed back. Every
    // end has an even number of edges, so the runs all close; without the repeat two paths close
    // and the third stays open.
    let path = |y: f64| [line(0.0, 0.0, 1.0, y), line(1.0, y, 3.0, y), line(3.0, y, 4.0, 0.0)];
    let top_back = [line(4.0, 0.0, 3.0, 2.0), line(3.0, 2.0, 1.0, 2.0), line(1.0, 2.0, 0.0, 0.0)];
    let three_paths = [path(1.0), path(-1.0), path(2.0), top_back].concat();
    // An outer square, a cut line out to a smaller square turned the other way and back along the
    // same line: the edges run on, so they are published as listed.
    let cut_to_inner = [
        line(0.0, 0.0, 4.0, 0.0),
        line(4.0, 0.0, 4.0, 4.0),
        line(4.0, 4.0, 0.0, 4.0),
        line(0.0, 4.0, 0.0, 0.0),
        line(0.0, 0.0, 1.0, 1.0),
        line(1.0, 1.0, 1.0, 2.0),
        line(1.0, 2.0, 2.0, 2.0),
        line(2.0, 2.0, 2.0, 1.0),
        line(2.0, 1.0, 1.0, 1.0),
        line(1.0, 1.0, 0.0, 0.0),
    ];
    let diagonal_there_and_back = [
        line(0.0, 0.0, 2.0, 0.0),
        line(2.0, 0.0, 2.0, 2.0),
        line(2.0, 2.0, 0.0, 2.0),
        line(0.0, 2.0, 0.0, 0.0),
        line(0.0, 0.0, 1.0, 1.0),
        line(1.0, 1.0, 0.0, 0.0),
    ];
    // Two straight sides and an arc between their ends, each listed twice: the arc twice is kept
    // as two edges, so what is left of the loop is open and a straight segment would close it.
    let side_arc = "72\n2\n10\n0\n20\n0\n40\n1\n50\n0\n51\n180\n73\n1\n".to_string();
    let sides_and_arc =
        [line(-1.0, 0.0, 0.0, -1.0), line(-1.0, 0.0, 0.0, -1.0), line(0.0, -1.0, 1.0, 0.0), line(0.0, -1.0, 1.0, 0.0), side_arc.clone(), side_arc];
    // The same spline listed from each end (degree 1, controls (0,0) (1,1) (2,0), then reversed).
    let spline_from = |controls: [(u8, u8); 3]| {
        let groups: String = controls.iter().map(|(x, y)| format!("10\n{x}\n20\n{y}\n")).collect();
        format!("72\n4\n94\n1\n73\n0\n74\n0\n95\n5\n96\n3\n40\n0\n40\n0\n40\n1\n40\n2\n40\n2\n{groups}")
    };
    let spline_there_and_back = [spline_from([(0, 0), (1, 1), (2, 0)]), spline_from([(2, 0), (1, 1), (0, 0)])];
    // A curve of degree 2 and the same curve listed from its other end: its knots, written as 1
    // less each, are 0.7 where the curve has 0.3, and 1 - 0.7 is not exactly 0.3.
    let quadratic = |knot: f64, controls: [(u8, u8); 4]| {
        let groups: String = controls.iter().map(|(x, y)| format!("10\n{x}\n20\n{y}\n")).collect();
        format!("72\n4\n94\n2\n73\n0\n74\n0\n95\n7\n96\n4\n40\n0\n40\n0\n40\n0\n40\n{knot}\n40\n1\n40\n1\n40\n1\n{groups}")
    };
    let rounded_there_and_back = [quadratic(0.3, [(0, 0), (0, 2), (2, 1), (2, 0)]), quadratic(1.0 - 0.3, [(2, 0), (2, 1), (0, 2), (0, 0)])];
    // Two runs that each go out and back along a line, one above the other.
    let two_flat_runs = [
        line(0.0, 0.0, 1.0, 0.0),
        line(1.0, 0.0, 2.0, 0.0),
        line(2.0, 0.0, 0.0, 0.0),
        line(0.0, 1.0, 1.0, 1.0),
        line(1.0, 1.0, 2.0, 1.0),
        line(2.0, 1.0, 0.0, 1.0),
    ];
    for (name, edges, kept, area) in [
        ("a loop that crosses itself", &bow_tie[..], true, 0.0),
        ("splines with other weights", &lens[..], true, 0.2246),
        ("three paths, one listed back", &three_paths[..], false, 0.0),
        ("a cut line out to an inner square and back", &cut_to_inner[..], true, 15.0),
        ("a diagonal out and back", &diagonal_there_and_back[..], true, 4.0),
        ("sides and an arc, each twice", &sides_and_arc[..], false, 0.0),
        ("a spline there and back", &spline_there_and_back[..], false, 0.0),
        ("a spline there and back, knots rounded", &rounded_there_and_back[..], false, 0.0),
        ("two runs that are each a line there and back", &two_flat_runs[..], false, 0.0),
        ("a bent line there and back", &bent, false, 0.0),
        ("an arc listed twice", &arc_twice, false, 0.0),
        ("a triangle with a line out and back", &spur, true, 2.0),
        ("a gap that is small next to a far control point", &far_control, false, 0.0),
        ("rounded corners", &sides[..], true, 2.0),
        ("mixed edges", &mixed, true, 2.0),
        ("half a circle", &half, true, half_circle),
        ("three sides", &sides[..3], false, 0.0),
        ("a line there and back", &there_and_back, false, 0.0),
        ("a line between the ends of a spline's control points", &past_its_ends, false, 0.0),
        ("a line between the ends of the spline", &at_its_ends, true, 1.0 / 3.0),
        ("a line across the outline of a spline's control points", &uneven, true, 1.0 / 12.0),
    ] {
        let text = |flags: i32| {
            format!(
                "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n2\nSOLID\n70\n1\n91\n1\n92\n{flags}\n93\n{}\n{}97\n0\n75\n0\n98\n0\n0\nENDSEC\n0\nEOF\n",
                edges.len(),
                edges.concat()
            )
        };
        let loops = |flags: i32| hatches(&read(text(flags).as_bytes(), "h.dxf").unwrap())[0].loops.clone();
        let flagged = loops(33);
        let got = cadcraft_doc::Region { loops: flagged.clone() }.area();
        assert!((got - area).abs() < 0.01, "{name}: area {got}");
        assert_eq!(flagged, if kept { loops(1) } else { Vec::new() }, "{name}");
    }
}

/// An arbitrary handle (group 320) an application stored goes into a DWG as the save wrote it, and no record
/// has its number: not one the encoder adds either, the dictionaries a drawing doesn't have (#4685).
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn an_arbitrary_handle_saved_as_read_names_no_record_of_a_dwg() {
    crate::dwg_worker::allow_in_process();
    // Past every number the save gives a record, the encoder's too.
    let values: String = (0x1000..0x1800).map(|h| format!("320\n{h:X}\n")).collect();
    let src = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\n10\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nDEMO\n350\n11\n\
         0\nXRECORD\n5\n11\n330\n10\n100\nAcDbXrecord\n280\n1\n{values}0\nENDSEC\n0\nEOF\n"
    );
    let d = read(src.as_bytes(), "x.dxf").unwrap();
    let stored = |text: &str| -> Vec<String> {
        let pairs = dxf_pairs(text);
        let record = dxf_records(&pairs, "XRECORD").into_iter().find(|r| group(r, "320").is_some()).expect("the XRECORD");
        record.iter().filter(|p| p.0 == "320").map(|p| p.1.clone()).collect()
    };
    let (bridge, _) = dxf_write::dwg_bridge(&d, Version::R2018).unwrap();
    let saved = String::from_utf8(craft_dwg::dwg_to_dxf(&write_dwg(&d, Version::R2018).unwrap().0).unwrap()).unwrap();
    let (read_in, kept) = (stored(&src), stored(&saved));
    assert_eq!(kept, stored(&bridge), "the encoder changes no value");
    let pairs = dxf_pairs(&saved);
    let records: std::collections::HashSet<&str> = pairs.iter().filter(|p| p.0 == "5" || p.0 == "105").map(|p| p.1.as_str()).collect();
    // The save clears a number that one of its records has, and only such a number.
    let expected: Vec<&str> = read_in.iter().map(|v| if records.contains(v.as_str()) { "0" } else { v }).collect();
    assert_eq!(kept, expected, "no value is lost, and none is the number of a record");
}

/// The DWG writer adds its full variable dictionary when a lone table-style dictionary is omitted
/// (#3972). A reference to either record keeps both, so the pointer stays valid.
#[test]
fn a_lone_table_style_variable_that_a_record_points_at_stays_in_the_dwg_bridge() {
    let src = |pointer: &str| {
        format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
             0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\n10\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nACME\n350\n14\n3\nAcDbVariableDictionary\n350\n12\n\
             0\nDICTIONARY\n5\n12\n330\n10\n100\nAcDbDictionary\n281\n1\n3\nCTABLESTYLE\n350\n13\n\
             0\nDICTIONARYVAR\n5\n13\n330\n12\n100\nDictionaryVariables\n280\n0\n1\nStandard\n\
             0\nXRECORD\n5\n14\n330\n10\n100\nAcDbXrecord\n280\n1\n{pointer}0\nENDSEC\n0\nEOF\n"
        )
    };
    let pointed_at = |pointer: &str| {
        let d = read(src(pointer).as_bytes(), "x.dxf").unwrap();
        let (bridge, _) = dxf_write::dwg_bridge(&d, Version::R2018).unwrap();
        let pairs = dxf_pairs(&bridge);
        let record = dxf_records(&pairs, "XRECORD").into_iter().find(|r| group(r, "340").is_some());
        let variables = dxf_records(&pairs, "DICTIONARYVAR").len();
        (record.and_then(|r| group(r, "340")).map(str::to_string), variables)
    };
    let (target, variables) = pointed_at("340\n13\n");
    assert!(target.is_some_and(|t| t != "0"), "the pointer to the variable is kept");
    assert_eq!(variables, 1);
    let (target, variables) = pointed_at("340\n12\n");
    assert!(target.is_some_and(|t| t != "0"), "the pointer to the dictionary is kept");
    assert_eq!(variables, 1);
    // Nothing points at them: they are left out.
    let (target, variables) = pointed_at("");
    assert_eq!(target, None);
    assert_eq!(variables, 0);
}

#[test]
fn a_lone_table_style_variable_referenced_by_xdata_stays_in_the_dwg_bridge() {
    for (kind, source, target, target_kind) in [("LINE", 0x20, "13", "DICTIONARYVAR"), ("ATTRIB", 0x40, "12", "DICTIONARY")] {
        let xdata = format!("1001\nAPP\n1005\n{target}\n");
        let (line_data, attrib_data) = if kind == "LINE" { (xdata.as_str(), "") } else { ("", xdata.as_str()) };
        let src = format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
             0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n70\n2\n10\n0\n20\n0\n30\n0\n3\nB\n\
             0\nATTDEF\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nx\n3\n\n2\nT\n70\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n20\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n{line_data}\
             0\nINSERT\n5\n40\n8\n0\n66\n1\n2\nB\n10\n0\n20\n0\n30\n0\n\
             0\nATTRIB\n5\n41\n330\n40\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nv\n2\nT\n70\n0\n{attrib_data}\
             0\nSEQEND\n5\n42\n330\n40\n8\n0\n0\nENDSEC\n\
             0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\n10\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nAcDbVariableDictionary\n350\n12\n\
             0\nDICTIONARY\n5\n12\n330\n10\n100\nAcDbDictionary\n281\n1\n3\nCTABLESTYLE\n350\n13\n\
             0\nDICTIONARYVAR\n5\n13\n330\n12\n100\nDictionaryVariables\n280\n0\n1\nStandard\n0\nENDSEC\n0\nEOF\n"
        );
        let mut d = read_dxf(src.as_bytes()).unwrap();
        let (bridge, _) = dxf_write::dwg_bridge(&d, Version::R2018).unwrap();
        let pairs = dxf_pairs(&bridge);
        let reference = dxf_records(&pairs, kind).into_iter().find_map(|r| group(r, "1005")).expect("the xdata handle");
        assert_ne!(reference, "0", "the {kind} reference was cleared");
        let target = dxf_records(&pairs, target_kind).into_iter().find(|r| group(r, "5") == Some(reference)).expect("the referenced record");
        if target_kind == "DICTIONARY" {
            assert_eq!(group(target, "3"), Some("CTABLESTYLE"));
        } else {
            assert_eq!(group(target, "1"), Some("Standard"));
        }

        assert!(d.remove_entity(Handle(source)).is_some());
        let (bridge, _) = dxf_write::dwg_bridge(&d, Version::R2018).unwrap();
        assert!(dxf_records(&dxf_pairs(&bridge), "DICTIONARYVAR").is_empty(), "the last reference was removed");
    }
}
