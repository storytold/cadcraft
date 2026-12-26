//! Left-justified TEXT with a vertical alignment (TL, ML, BL) is placed by its alignment point
//! (DXF group 11), like every justification but baseline-left; group 10 is then a computed point
//! on the baseline (#342).

use cadcraft_doc::{EntityKind, Space, entity_bounds};

/// One TEXT, height 1, "AB", group 72 = 0 and group 73 = `v`, with group 10 at `p10`, group 11 at
/// `p11`, and `extra` group codes.
fn dxf(v: i32, p10: (f64, f64), p11: (f64, f64), extra: &str) -> String {
    format!(
        "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n{}\n20\n{}\n40\n1\n1\nAB\n72\n0\n11\n{}\n21\n{}\n{extra}73\n{v}\n0\nENDSEC\n0\nEOF\n",
        p10.0, p10.1, p11.0, p11.1
    )
}

/// (rendered box, extents box) of the drawing's only object, as (min x, min y, max x, max y).
fn boxes(text: &str) -> ([f64; 4], [f64; 4]) {
    let d = cadcraft_io::read(text.as_bytes(), "t.dxf").unwrap();
    let r = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default()).bounds;
    let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Text(_))).map(|e| entity_bounds(&d, e, 0)).unwrap();
    ([r.min.x, r.min.y, r.max.x, r.max.y], [e.min.x, e.min.y, e.max.x, e.max.y])
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn left_justified_text_is_placed_by_its_alignment_point() {
    // TL: the top-left of the text at the alignment point 0,0; the baseline one height lower.
    let (r, e) = boxes(&dxf(3, (0.0, -1.0), (0.0, 0.0), ""));
    // Drawn where the same text starting at (0,-1) on its baseline is.
    let (start, _) = boxes(&dxf(0, (0.0, -1.0), (0.0, 0.0), ""));
    assert!((-1e-9..0.05).contains(&r[0]), "TL starts at its alignment point: {r:?}");
    assert!(near(r[3], 0.0) && (0..4).all(|i| near(r[i], start[i])), "TL drawn at {r:?}, want {start:?}");
    assert!(near(e[0], 0.0) && near(e[3], 0.0) && near(e[1], -1.0), "TL extents {e:?}");
    // ML: the middle of the text height at the alignment point.
    let (r, e) = boxes(&dxf(2, (0.0, -0.5), (0.0, 0.0), ""));
    assert!(near(r[3], 0.5) && near(e[3], 0.5) && near(e[1], -0.5), "ML drawn at {r:?}, extents {e:?}");
    // BL: the descender line at the alignment point, so the baseline ("AB" has no descenders) a
    // third of the height above it.
    let (r, e) = boxes(&dxf(1, (0.0, 1.0 / 3.0), (0.0, 0.0), ""));
    assert!(near(r[1], 1.0 / 3.0) && near(e[1], 1.0 / 3.0) && near(e[3], 4.0 / 3.0), "BL drawn at {r:?}, extents {e:?}");

    // Mirrored (extrusion 0,0,-1): the OCS points (-10,4) and (-10,5) are WCS (10,4) and (10,5);
    // drawn readable, the text runs left from its alignment point with its top there.
    // that is where the same text is drawn when it is right-justified there (group 72 = 2).
    let (r, _) = boxes(&dxf(3, (-10.0, 4.0), (-10.0, 5.0), "210\n0\n220\n0\n230\n-1\n"));
    let (right, _) = boxes(&dxf(3, (0.0, 0.0), (10.0, 5.0), "").replacen("\n72\n0\n", "\n72\n2\n", 1));
    // 'B' ends a tenth short of its advance at this height.
    assert!(r[2] <= 10.0 + 1e-9 && r[2] > 9.9 - 1e-9 && near(r[3], 5.0), "mirrored TL drawn at {r:?}");
    assert!((0..4).all(|i| near(r[i], right[i])), "mirrored TL drawn at {r:?}, want {right:?}");
}

#[test]
fn dxf_export_baseline_uses_raw_font_for_legacy_style() {
    use cadcraft_doc::{Drawing, Entity, EntityKind, HAlign, Handle, Text, TextStyle, VAlign};
    use cadcraft_geom::{Vec2, Vec3};

    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "LegacySans".into(), font: ".vnarial".into(), ..TextStyle::default() });

    let t = Text {
        insert: Vec3::new(-999.0, -999.0, 0.0),
        align_pt: Some(Vec3::new(100.0, 20.0, 0.0)),
        height: 2.5,
        value: "Sample Text".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "LegacySans".into(),
        halign: HAlign::Right,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let entity = Entity { handle: Handle(10), common: Default::default(), kind: EntityKind::Text(t.clone()) };
    let (_, tags) = cadcraft_io::entity_groups(&d, &entity);
    let x10 = tags.iter().find(|tag| tag.code == 10).map(|tag| tag.value.as_f64()).unwrap();

    let (h, v) = cadcraft_render::text_align(t.halign, t.valign);
    let p = cadcraft_fonts::TextParams {
        insert: t.insert.xy(),
        align_pt: Some(Vec2::new(100.0, 20.0)),
        height: t.height,
        rotation: t.rotation,
        width_factor: t.width_factor,
        oblique: t.oblique,
        h,
        v,
        backwards: t.backwards,
        upside_down: t.upside_down,
    };
    let x_raw = cadcraft_fonts::baseline_start(&cadcraft_fonts::TextFont::resolve_raw(".vnarial"), &t.value, &p).x;
    assert!((x10 - x_raw).abs() < 1e-9, "exported baseline x ({x10}) should match resolve_raw ({x_raw})");

    let resolved_font = cadcraft_fonts::TextFont::resolve(".vnarial");
    if resolved_font.is_outline() {
        let x_resolved = cadcraft_fonts::baseline_start(&resolved_font, &t.value, &p).x;
        assert!((x10 - x_resolved).abs() > 1e-3, "resolve_raw baseline ({x10}) should differ from substituted outline resolve ({x_resolved})");
    }
}

#[test]
fn legacy_vietnamese_dxf_roundtrip_preserves_raw_text_and_transcodes_display() {
    use cadcraft_doc::{Drawing, EntityKind, MText, Space, Text, TextStyle};
    use cadcraft_geom::Vec3;

    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: ".VnTime".into(), font: ".VnTime".into(), ..TextStyle::default() });
    d.text_styles.push(TextStyle { name: "VNI-Helve".into(), font: "VNI-Helve".into(), ..TextStyle::default() });

    d.add(
        &Space::Model,
        Default::default(),
        EntityKind::Text(Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 2.5,
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            value: "B¶n vÏ chi tiÕt".into(),
            style: ".VnTime".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }),
    )
    .unwrap();

    d.add(
        &Space::Model,
        Default::default(),
        EntityKind::MText(MText {
            insert: Vec3::new(0.0, 10.0, 0.0),
            height: 2.5,
            width: 100.0,
            attach: 1,
            rotation: 0.0,
            style: "VNI-Helve".into(),
            contents: "NHOÂM 3003 DAØY 2MM".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    )
    .unwrap();

    let bytes = cadcraft_io::write(&d, "legacy.dxf").unwrap();
    let reopened = cadcraft_io::read(&bytes, "legacy.dxf").unwrap();

    assert_eq!(reopened.text_style(".VnTime").map(|s| s.font.as_str()), Some(".VnTime"));
    assert_eq!(reopened.text_style("VNI-Helve").map(|s| s.font.as_str()), Some("VNI-Helve"));

    let text_ent = reopened.model.iter().find_map(|e| match &e.kind {
        EntityKind::Text(t) => Some(t),
        _ => None,
    });
    let text_ent = text_ent.expect("TEXT entity preserved");
    assert_eq!(text_ent.value, "B¶n vÏ chi tiÕt");

    let mtext_ent = reopened.model.iter().find_map(|e| match &e.kind {
        EntityKind::MText(m) => Some(m),
        _ => None,
    });
    let mtext_ent = mtext_ent.expect("MTEXT entity preserved");
    assert_eq!(mtext_ent.contents, "NHOÂM 3003 DAØY 2MM");

    let layout = cadcraft_render::layout_mtext_entity(&reopened, mtext_ent);
    assert_eq!(layout.lines[0], "NHÔM 3003 DÀY 2MM");

    let (shaped, bounds) = cadcraft_render::place_text_entity(&reopened, text_ent, &text_ent.value);
    assert!(bounds.width() > 0.0);
    if !shaped.text.is_empty() {
        let chars: String = shaped.text.iter().map(|g| g.ch).collect();
        assert_eq!(chars, "Bảnvẽchitiết");
    }
}

#[test]
fn legacy_vietnamese_table_and_attrib_dxf_roundtrip_preserves_multiline_raw_text() {
    // Why: DXF Save -> Reopen must preserve raw multiline \P legacy bytes in TABLE cells and block ATTRIBs while rendering transcoded Unicode.
    use cadcraft_doc::{
        Attrib, Block, CellStyle, Common, Drawing, Entity, EntityKind, HAlign, Insert, Space, Table, TableCell, Text, TextStyle, VAlign,
    };
    use cadcraft_geom::Vec3;
    use std::sync::Arc;

    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: ".VnTime".into(), font: ".VnTime".into(), ..TextStyle::default() });
    d.table_styles[0].set_cell_style(CellStyle { name: CellStyle::DATA.into(), text_style: ".VnTime".into(), ..CellStyle::default() });

    let tbl = Table {
        col_widths: vec![40.0],
        row_heights: vec![20.0],
        cells: vec![vec![TableCell { text: "B¶n vÏ\\Pchi tiÕt".into(), ..TableCell::default() }]],
        ..Table::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(tbl)).unwrap();

    let mut blk = Block::new("TitleBlk");
    let h = d.new_handle();
    blk.entities.push(Entity::new(
        h,
        EntityKind::Text(Text {
            insert: Vec3::ZERO,
            align_pt: None,
            height: 2.5,
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            value: "A".into(),
            style: ".VnTime".into(),
            halign: HAlign::Left,
            valign: VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }),
    ));
    d.blocks.insert("TitleBlk".into(), Arc::new(blk));
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(Insert {
            block: "TitleBlk".into(),
            insert: Vec3::new(0.0, 50.0, 0.0),
            attribs: vec![Attrib {
                tag: "TITLE".into(),
                text: Text {
                    insert: Vec3::new(0.0, 50.0, 0.0),
                    align_pt: None,
                    height: 2.5,
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    value: "MÆt b»ng\\PkÕt cÊu".into(),
                    style: ".VnTime".into(),
                    halign: HAlign::Left,
                    valign: VAlign::Baseline,
                    backwards: false,
                    upside_down: false,
                },
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            }],
            ..Insert::default()
        }),
    )
    .unwrap();

    let bytes = cadcraft_io::write(&d, "office_tbl_attr.dxf").unwrap();
    let reopened = cadcraft_io::read(&bytes, "office_tbl_attr.dxf").unwrap();

    let tbl_back = reopened
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Table(t) => Some(t),
            _ => None,
        })
        .expect("TABLE preserved");
    assert_eq!(tbl_back.cells[0][0].text, "B¶n vÏ\\Pchi tiÕt");
    let tbl_geom = cadcraft_render::table_geometry(&reopened, tbl_back);
    let tbl_layout = cadcraft_render::layout_table_text(&reopened, &tbl_geom.texts[0]);
    assert_eq!(tbl_layout.lines, vec!["Bản vẽ", "chi tiết"]);

    let ins_back = reopened
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i),
            _ => None,
        })
        .expect("INSERT preserved");
    assert_eq!(ins_back.attribs[0].text.value, "MÆt b»ng\\PkÕt cÊu");
    assert_eq!(cadcraft_render::display_text(reopened.text_style(".VnTime").unwrap(), &ins_back.attribs[0].text.value), "Mặt bằng\\Pkết cấu");
}
