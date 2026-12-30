//! MTEXT columns and paragraph codes survive a DXF round trip (#532): the column groups
//! 75/76/78/79/48/49/50, tabs as `^I`, carets as `^ `.

use cadcraft_doc::{Common, Drawing, EntityKind, MText, MTextColumnType, MTextColumns, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{SaveOptions, Version, entity_from_groups, read_dxf, write_dxf, write_with};
use craft_dxf::Tag;

fn mtext(contents: &str, rotation: f64, columns: Option<MTextColumns>) -> MText {
    MText {
        insert: Vec3::new(1.0, 2.0, 0.0),
        height: 0.5,
        width: 6.0,
        attach: 1,
        rotation,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns,
        background: None,
    }
}

fn round_trip(t: MText) -> (MText, String) {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(t)).unwrap();
    let dxf = write_dxf(&d);
    let back = read_dxf(dxf.as_bytes()).unwrap();
    match back.model.iter().find_map(|e| match &e.kind {
        EntityKind::MText(t) => Some(t.clone()),
        _ => None,
    }) {
        Some(t) => (t, dxf),
        None => panic!("no mtext"),
    }
}

#[test]
fn static_columns_round_trip() {
    let c = MTextColumns { kind: MTextColumnType::Static, count: 3, gutter: 1.25, height: 7.5, ..Default::default() };
    let (t, dxf) = round_trip(mtext("one\\Ntwo", 0.0, Some(c.clone())));
    assert_eq!(t.columns, Some(c));
    assert_eq!(t.width, 6.0);
    // Group 50 after the column type is a column height, not the rotation.
    assert_eq!(t.rotation, 0.0);
    assert!(dxf.contains(" 75\r\n1\r\n"), "column type written");
}

#[test]
fn dynamic_manual_heights_and_rotation_round_trip() {
    let c = MTextColumns {
        kind: MTextColumnType::Dynamic,
        count: 3,
        gutter: 0.5,
        height: 5.0,
        auto_height: false,
        heights: vec![5.0, 3.0, 4.0],
        flow_reversed: true,
    };
    let (t, _) = round_trip(mtext("a b c", 0.5, Some(c.clone())));
    assert_eq!(t.columns, Some(c));
    assert!((t.rotation - 0.5).abs() < 1e-9);
    let auto = MTextColumns { kind: MTextColumnType::Dynamic, count: 1, gutter: 0.5, height: 4.0, auto_height: true, ..Default::default() };
    assert_eq!(round_trip(mtext("x", 0.0, Some(auto.clone()))).0.columns, Some(auto));
}

#[test]
fn paragraph_codes_tabs_and_carets_round_trip() {
    let contents = "\\pxi-3,l3,t3;1.\tFirst\\P2.\tSecond {\\H0.7x;\\S+0.1^-0.2;}";
    let (t, dxf) = round_trip(mtext(contents, 0.0, None));
    assert_eq!(t.contents, contents);
    assert!(t.columns.is_none());
    assert!(dxf.contains("1.^IFirst") && dxf.contains("^ -0.2"), "tab as ^I, caret as ^ ");
    // Older files with a bare caret keep it.
    let old = dxf.replace("^ -0.2", "^-0.2");
    let back = read_dxf(old.as_bytes()).unwrap();
    assert!(back.model.iter().any(|e| matches!(&e.kind, EntityKind::MText(m) if m.contents == contents)));
}

#[test]
fn legacy_column_groups_stay_in_the_mtext_subclass() {
    // Columns as other programs write them (#2247): the column width (48) and the height count
    // (the first 50) are groups of the AcDbMText subclass, not the entity's linetype scale and a
    // column height.
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(mtext("x", 0.0, None))).unwrap();
    let legacy =
        " 75\r\n1\r\n 76\r\n3\r\n 78\r\n0\r\n 79\r\n0\r\n 48\r\n12.5\r\n 49\r\n2.5\r\n 50\r\n3\r\n 50\r\n20.0\r\n 50\r\n20.0\r\n 50\r\n20.0\r\n";
    let dxf = write_dxf(&d).replacen(" 44\r\n1.0\r\n", &format!(" 44\r\n1.0\r\n{legacy}"), 1);
    assert!(dxf.contains(" 75\r\n"), "legacy groups inserted");
    let back = read_dxf(dxf.as_bytes()).unwrap();
    let Some(e) = back.model.iter().find(|e| matches!(e.kind, EntityKind::MText(_))) else { panic!("no mtext") };
    assert_eq!(e.common.ltscale, 1.0, "48 is the column width, not the linetype scale");
    let EntityKind::MText(t) = &e.kind else { panic!("no mtext") };
    let c = MTextColumns { kind: MTextColumnType::Static, count: 3, gutter: 2.5, height: 20.0, ..Default::default() };
    assert_eq!(t.columns, Some(c));
    // Written back as read: the height count before the heights.
    let out = write_dxf(&back);
    assert!(out.contains(" 50\r\n3\r\n 50\r\n20.0\r\n"), "height count before the heights");
}

#[test]
fn heights_written_without_a_count_are_all_kept() {
    // Files written before the height count (CADCraft up to f536bf4) have group 76 = n and n
    // heights, no count: the first 50 is a height there (#2247 review).
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(mtext("x", 0.0, None))).unwrap();
    let dxf = write_dxf(&d);
    for (heights, old) in [
        (vec![7.0], " 75\r\n2\r\n 76\r\n1\r\n 78\r\n0\r\n 79\r\n0\r\n 48\r\n12.5\r\n 49\r\n2.5\r\n 50\r\n7.0\r\n"),
        (
            vec![5.0, 3.0, 4.0],
            " 75\r\n2\r\n 76\r\n3\r\n 78\r\n0\r\n 79\r\n0\r\n 48\r\n12.5\r\n 49\r\n2.5\r\n 50\r\n5.0\r\n 50\r\n3.0\r\n 50\r\n4.0\r\n",
        ),
    ] {
        let back = read_dxf(dxf.replacen(" 44\r\n1.0\r\n", &format!(" 44\r\n1.0\r\n{old}"), 1).as_bytes()).unwrap();
        let Some(EntityKind::MText(t)) = back.model.iter().map(|e| &e.kind).find(|k| matches!(k, EntityKind::MText(_))) else { panic!("no mtext") };
        let n = heights.len();
        let c = MTextColumns {
            kind: MTextColumnType::Dynamic,
            count: n as u16,
            gutter: 2.5,
            height: heights.iter().copied().fold(0.0, f64::max),
            auto_height: false,
            heights: heights.clone(),
            flow_reversed: false,
        };
        assert_eq!(t.columns, Some(c), "{n} heights without a count");
        // Written back with the count, and still n columns.
        let out = write_dxf(&back);
        assert!(out.contains(&format!(" 76\r\n{n}\r\n 78\r\n")), "76 stays {n}: {out}");
        assert!(out.contains(&format!(" 50\r\n{n}\r\n 50\r\n{:.1}\r\n", heights[0])), "count then the first height: {out}");
    }
}

#[test]
fn heights_inside_an_application_group_are_not_column_heights() {
    // An application-defined group (102 {...}) in the record may hold a 50 of its own: it is
    // neither a height nor the count that tells a legacy record apart (#2247 review).
    let tags = [
        Tag::s(8, "0"),
        Tag::f(40, 0.5),
        Tag::f(41, 12.5),
        Tag::s(1, "x"),
        Tag::i(75, 2),
        Tag::i(76, 3),
        Tag::i(78, 0),
        Tag::i(79, 0),
        Tag::f(48, 12.5),
        Tag::f(49, 2.5),
        Tag::f(50, 5.0),
        Tag::f(50, 3.0),
        Tag::f(50, 4.0),
        Tag::s(102, "{ACME_APP"),
        Tag::f(50, 8.0),
        Tag::s(102, "}"),
    ];
    let Some((_, EntityKind::MText(t))) = entity_from_groups("MTEXT", &tags) else { panic!("MTEXT was not read") };
    let c = MTextColumns {
        kind: MTextColumnType::Dynamic,
        count: 3,
        gutter: 2.5,
        height: 5.0,
        auto_height: false,
        heights: vec![5.0, 3.0, 4.0],
        flow_reversed: false,
    };
    assert_eq!(t.columns, Some(c));
}

#[test]
fn empty_manual_heights_round_trip() {
    // A dynamic manual column with no heights stays without heights: no count is written for an
    // empty list (a lone 50 = 0 would read back as one height of 0) (#2247 review).
    let c = MTextColumns {
        kind: MTextColumnType::Dynamic,
        count: 1,
        gutter: 0.5,
        height: 0.0,
        auto_height: false,
        heights: Vec::new(),
        flow_reversed: false,
    };
    let (t, dxf) = round_trip(mtext("x", 0.0, Some(c.clone())));
    assert_eq!(t.columns, Some(c));
    assert!(!dxf.contains(" 50\r\n0\r\n"), "no height count for an empty list: {dxf}");
}

#[test]
fn hostile_column_groups_do_not_panic() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(mtext("x", 0.0, None))).unwrap();
    let dxf = write_dxf(&d);
    for extra in [
        " 75\r\n2\r\n 76\r\n-5\r\n 50\r\nnan\r\n",
        " 75\r\n1\r\n 76\r\n99999999\r\n 48\r\n-1\r\n 49\r\ninf\r\n",
        " 75\r\n7\r\n",
        &" 75\r\n2\r\n 50\r\n1e308\r\n".repeat(3000),
        "1001\r\nACAD\r\n1000\r\nACAD_MTEXT_COLUMN_INFO_BEGIN\r\n1070\r\n75\r\n1000\r\nACAD_MTEXT_COLUMN_INFO_END\r\n",
        "1001\r\nACAD\r\n1000\r\nACAD_MTEXT_COLUMN_INFO_BEGIN\r\n1070\r\n75\r\n1070\r\n2\r\n1070\r\n76\r\n1070\r\n-9\r\n",
    ] {
        let bad = dxf.replacen(" 44\r\n", &format!("{extra} 44\r\n"), 1);
        let _ = read_dxf(bad.as_bytes());
    }
}

#[test]
fn embedded_groups_do_not_supply_mtext_common_ltscale() {
    // Without subclass markers, an embedded object (101) reuses 48 for its own data (#2247, test from #2276).
    let tags = [Tag::s(8, "0"), Tag::f(40, 0.5), Tag::f(41, 12.5), Tag::s(1, "own text"), Tag::s(101, "Embedded Object"), Tag::f(48, 99.0)];
    let Some((common, _)) = entity_from_groups("MTEXT", &tags) else { panic!("MTEXT was not read") };
    assert_eq!(common.ltscale, 1.0, "48 after 101 belongs to the embedded object");
}

#[test]
fn layer_after_an_entmake_subclass_marker_is_kept() {
    // An entity list built by hand may put a subclass marker before the layer and have no AcDbEntity
    // marker at all: the whole list is then the entity's (#2247 review).
    let tags = [Tag::s(100, "AcDbLine"), Tag::s(8, "Walls"), Tag::i(62, 3), Tag::f(10, 0.0), Tag::f(20, 0.0), Tag::f(11, 1.0), Tag::f(21, 0.0)];
    let Some((common, _)) = entity_from_groups("LINE", &tags) else { panic!("LINE was not read") };
    assert_eq!(common.layer, "Walls");
    assert_eq!(common.color, cadcraft_color::Color::from_aci(3));
}

#[test]
fn markers_inside_an_application_group_do_not_end_the_entity_groups() {
    // An application-defined group (102 {...} before AcDbEntity) may hold any code, 100 and 101
    // included: the entity's layer and colour come after it (#2247 review).
    let tags = [
        Tag::s(5, "A1"),
        Tag::s(102, "{ACME_APP"),
        Tag::s(100, "AcmeMarker"),
        Tag::s(101, "AcmeObject"),
        Tag::s(102, "}"),
        Tag::s(100, "AcDbEntity"),
        Tag::s(8, "Walls"),
        Tag::i(62, 3),
        Tag::s(100, "AcDbLine"),
        Tag::f(10, 0.0),
        Tag::f(20, 0.0),
        Tag::f(11, 1.0),
        Tag::f(21, 0.0),
    ];
    let Some((common, _)) = entity_from_groups("LINE", &tags) else { panic!("LINE was not read") };
    assert_eq!(common.layer, "Walls");
    assert_eq!(common.color, cadcraft_color::Color::from_aci(3));
}

/// An MTEXT list as `entget` gives it, with `extra` groups after its text and column groups.
fn marked_mtext_with(width_groups: Vec<Tag>, extra: Vec<Tag>) -> Vec<Tag> {
    let mut tags = vec![
        Tag::s(100, "AcDbEntity"),
        Tag::s(8, "0"),
        Tag::s(100, "AcDbMText"),
        Tag::f(10, 0.0),
        Tag::f(20, 0.0),
        Tag::f(40, 1.0),
        Tag::f(41, 24.0),
    ];
    tags.extend(width_groups);
    tags.extend(extra);
    tags
}

#[test]
fn a_repeated_column_type_does_not_turn_the_column_width_into_linetype_scale() {
    // The reader takes the first column type and the first 48 after it as the column width,
    // whatever column types follow it.
    let tags = marked_mtext_with(vec![Tag::i(75, 1), Tag::i(76, 2), Tag::i(75, 0), Tag::f(48, 12.0)], vec![]);
    let (common, t) = mtext_from_groups(&tags);
    assert_eq!(t.width, 12.0);
    assert_eq!(common.ltscale, 1.0);
    // A repeated valid column type after the width does not hide an appended scale.
    let tags = marked_mtext_with(vec![Tag::i(75, 1), Tag::i(76, 2), Tag::f(48, 12.0), Tag::i(75, 2)], vec![Tag::f(48, 2.5)]);
    let (common, t) = mtext_from_groups(&tags);
    assert_eq!(t.width, 12.0);
    assert_eq!(common.ltscale, 2.5);
    // An application's group 101 ahead of the columns does not hide them.
    let app = vec![Tag::s(102, "{APP"), Tag::s(101, "AppObject"), Tag::s(102, "}"), Tag::i(75, 1), Tag::i(76, 2), Tag::f(48, 12.0)];
    assert_eq!(mtext_from_groups(&marked_mtext_with(app, vec![])).0.ltscale, 1.0);
    // With no valid first column type, a 48 is the scale.
    let tags = marked_mtext_with(vec![Tag::i(75, 0), Tag::i(75, 1), Tag::f(48, 3.0)], vec![]);
    assert_eq!(mtext_from_groups(&tags).0.ltscale, 3.0);
}

#[test]
fn many_repeated_late_groups_are_placed_in_one_pass() {
    // A late group replaces the earlier one of its property, and of a code given again the
    // last counts, however many there are.
    const N: usize = 100_000;
    let mut tags = vec![Tag::s(100, "AcDbEntity"), Tag::s(8, "0")];
    tags.extend((0..N).map(|_| Tag::i(60, 0)));
    tags.extend([Tag::s(100, "AcDbLine"), Tag::f(10, 0.0), Tag::f(20, 0.0), Tag::f(11, 1.0), Tag::f(21, 0.0)]);
    tags.extend((0..N).map(|i| Tag::f(48, 1.0 + i as f64)));
    tags.extend((0..N).map(|i| Tag::i(60, (i % 2) as i64)));
    let Some((common, _)) = entity_from_groups("LINE", &tags) else { panic!("LINE was not read") };
    assert_eq!(common.ltscale, N as f64);
    assert!(!common.visible, "the last of the appended 60 hides it");
}

// ---- #2248: R2018 embedded column object ----

fn embedded_tags(count: i64, width: f64, gutter: f64, heights: &[f64]) -> Vec<craft_dxf::Tag> {
    use craft_dxf::Tag;
    let mut v = vec![
        Tag::s(8, "0"),
        Tag::f(10, 10.0),
        Tag::f(20, 10.0),
        Tag::f(30, 0.0),
        Tag::f(40, 2.5),
        Tag::f(41, width),
        Tag::i(71, 5),
        Tag::i(72, 5),
        Tag::s(1, "Hello"),
        Tag::s(101, "Embedded Object"),
        Tag::i(70, 1),
        Tag::f(10, 1.0),
        Tag::f(20, 0.0),
        Tag::f(30, 0.0),
        Tag::f(11, 10.0),
        Tag::f(21, 10.0),
        Tag::f(31, 0.0),
        Tag::f(40, width),
        Tag::f(41, 0.0),
        Tag::f(42, width),
        Tag::f(43, 0.0),
        Tag::i(71, 1),
        Tag::i(72, count),
        Tag::f(44, width),
        Tag::f(45, gutter),
        Tag::i(73, 0),
        Tag::i(74, 0),
    ];
    v.extend(heights.iter().map(|h| Tag::f(46, *h)));
    v
}

fn mtext_from_groups(tags: &[craft_dxf::Tag]) -> (Common, MText) {
    let Some((common, EntityKind::MText(t))) = entity_from_groups("MTEXT", tags) else { panic!("MTEXT was not read") };
    (common, t)
}

/// The DXF of `t` written as `version` and its MTEXT record only (other sections reuse the codes).
fn dxf_as(t: &MText, version: Version) -> (String, String) {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::MText(t.clone())).unwrap();
    let bytes = write_with(&d, "x.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let from = text.find("  0\r\nMTEXT\r\n").expect("an MTEXT");
    let len = text[from + 5..].find("  0\r\n").map_or(text.len() - from, |n| n + 5);
    let record = text[from..from + len].to_string();
    (text, record)
}

#[test]
fn embedded_object_does_not_leak_into_the_entity() {
    // A single column (the usual R2018 block of a plain MTEXT): 44 is the column width, not the
    // line spacing factor, and the columns are kept.
    let (_, t) = mtext_from_groups(&embedded_tags(1, 38.8, 12.5, &[0.0]));
    assert_eq!(t.line_spacing, 1.0, "44 of the embedded object is the column width");
    assert_eq!(t.attach, 5);
    assert_eq!(t.width, 38.8);
    let c = MTextColumns { kind: MTextColumnType::Static, count: 1, gutter: 12.5, height: 0.0, ..Default::default() };
    assert_eq!(t.columns, Some(c));
}

#[test]
fn embedded_static_columns_are_read() {
    let (_, t) = mtext_from_groups(&embedded_tags(3, 12.5, 2.5, &[20.0, 20.0, 20.0]));
    let c = MTextColumns { kind: MTextColumnType::Static, count: 3, gutter: 2.5, height: 20.0, ..Default::default() };
    assert_eq!(t.columns, Some(c));
}

#[test]
fn embedded_column_height_is_the_entitys_defined_height() {
    // As ezdxf and AutoCAD write static columns: the height in the entity's 46, none in the object.
    let mut tags = embedded_tags(3, 12.5, 2.5, &[]);
    let at = tags.iter().position(|t| t.code == 101).unwrap();
    tags.insert(at, craft_dxf::Tag::f(46, 20.0));
    let (_, t) = mtext_from_groups(&tags);
    assert_eq!(t.columns.map(|c| c.height), Some(20.0));
}

#[test]
fn r2018_writes_the_embedded_object_and_older_versions_the_legacy_groups() {
    let (_, t) = mtext_from_groups(&embedded_tags(3, 12.5, 2.5, &[20.0, 20.0, 20.0]));
    let (full, r2018) = dxf_as(&t, Version::R2018);
    assert!(r2018.contains("101\r\nEmbedded Object\r\n"), "R2018 keeps the embedded object");
    assert!(!r2018.contains(" 75\r\n"), "no legacy column groups in R2018");
    assert!(r2018.contains(" 72\r\n5\r\n"), "the flow direction (72) is kept");
    assert!(r2018.contains(" 44\r\n12.5\r\n 45\r\n2.5\r\n"), "column width and gutter");
    let own = r2018.split("Embedded Object").next().unwrap_or_default();
    assert!(own.contains(" 44\r\n1.0\r\n") && !own.contains(" 44\r\n12.5\r\n"), "the entity's line spacing is not the column width");
    let back = read_dxf(full.as_bytes()).unwrap();
    let Some(EntityKind::MText(b)) = back.model.iter().map(|e| e.kind.clone()).find(|k| matches!(k, EntityKind::MText(_))) else {
        panic!("no mtext")
    };
    assert_eq!(b.columns, t.columns);
    let (_, r2000) = dxf_as(&t, Version::R2000);
    assert!(!r2000.contains("Embedded Object"), "R2000 has no embedded object");
    assert!(r2000.contains(" 75\r\n1\r\n"), "R2000 keeps the legacy column groups");
}

#[test]
fn dynamic_auto_height_embedded_count_comes_from_the_total_width() {
    // A dynamic auto-height object stores no column count (72 = 0): the count is what 42 (total
    // width), 44 (column width) and 45 (gutter) hold, 3 * 50 + 2 * 12.5 = 175.
    let mut tags = embedded_tags(1, 50.0, 12.5, &[]);
    let at = tags.iter().position(|t| t.code == 101).unwrap();
    for t in &mut tags[at..] {
        *t = match t.code {
            42 => craft_dxf::Tag::f(42, 175.0),
            71 => craft_dxf::Tag::i(71, 2),
            72 => craft_dxf::Tag::i(72, 0),
            73 => craft_dxf::Tag::i(73, 1),
            _ => t.clone(),
        };
    }
    let (_, t) = mtext_from_groups(&tags);
    let c = t.columns.expect("columns");
    assert_eq!((c.kind, c.auto_height, c.count), (MTextColumnType::Dynamic, true, 3));
    assert_eq!(c.gutter, 12.5);
}

#[test]
fn dynamic_auto_height_count_comes_from_the_widths_when_72_is_zero() {
    // A dynamic auto-height object stores 0 in 72; the count is implied by the total width
    // (42 = n * 44 + (n - 1) * 45): (175 + 12.5) / (50 + 12.5) = 3.
    let mut tags = embedded_tags(0, 50.0, 12.5, &[]);
    let mut set = |code: i32, v: craft_dxf::Tag| {
        let at = tags.iter().rposition(|t| t.code == code).unwrap();
        tags[at] = v;
    };
    set(71, craft_dxf::Tag::i(71, 2));
    set(73, craft_dxf::Tag::i(73, 1));
    set(42, craft_dxf::Tag::f(42, 175.0));
    let (_, t) = mtext_from_groups(&tags);
    let c = t.columns.expect("columns");
    assert_eq!((c.kind, c.auto_height, c.count), (MTextColumnType::Dynamic, true, 3));
}

#[test]
fn embedded_column_width_wins_over_the_entitys_width() {
    // ZWCAD (and AutoCAD) write the total width of the columns in the entity's 41 and the column
    // width in the object's 44: an MTEXT's `width` is one column's, so 44 is what is read, and
    // what the R2018 object gets back (#2467 review).
    let mut tags = embedded_tags(3, 50.0, 12.5, &[20.0, 20.0, 20.0]);
    let own_41 = tags.iter().position(|t| t.code == 41).unwrap();
    tags[own_41] = craft_dxf::Tag::f(41, 175.0);
    for code in [40, 42] {
        let at = tags.iter().rposition(|t| t.code == code).unwrap();
        tags[at] = craft_dxf::Tag::f(code, 175.0);
    }
    let (_, t) = mtext_from_groups(&tags);
    assert_eq!(t.width, 50.0, "the column width, not the total");
    let (_, r2018) = dxf_as(&t, Version::R2018);
    assert!(r2018.contains(" 42\r\n175.0\r\n"), "total width kept:\n{r2018}");
    assert!(r2018.contains(" 44\r\n50.0\r\n 45\r\n12.5\r\n"), "column width and gutter kept:\n{r2018}");
}

// ---- #2238 A10: columns in the ACAD xdata, as AutoCAD keeps them before R2018 ----

/// An MTEXT record `handle` whose `ACAD` xdata is `xdata` (codes and values, one per word).
fn mtext_record(handle: &str, x: f64, width: f64, xdata: &str) -> String {
    let xdata: String = xdata.split_whitespace().map(|w| format!("{w}\n")).collect();
    format!(
        "0\nMTEXT\n5\n{handle}\n100\nAcDbEntity\n8\n0\n100\nAcDbMText\n10\n{x}\n20\n9\n40\n2.5\n41\n{width}\n71\n1\n1\ntext {handle}\n1001\nACAD\n{xdata}"
    )
}

fn drawing_of(records: &str) -> Drawing {
    let dxf = format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1024\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{records}0\nENDSEC\n0\nEOF\n");
    read_dxf(dxf.as_bytes()).expect("read")
}

fn mtext_at(d: &Drawing, handle: &str) -> MText {
    let h = cadcraft_doc::Handle::parse_hex(handle).expect("a handle");
    let Some(EntityKind::MText(t)) = d.entity(h).map(|e| &e.kind) else { panic!("no MTEXT {handle}") };
    t.clone()
}

fn set_mtext(d: &mut Drawing, handle: u64, set: impl Fn(&mut MText)) {
    d.model.modify(cadcraft_doc::Handle(handle), |e| {
        if let EntityKind::MText(t) = &mut e.kind {
            set(t);
        }
    });
}

/// The extended data the drawing keeps on an entity.
fn xdata_of(d: &Drawing, handle: u64) -> Vec<(i32, String)> {
    d.entity(cadcraft_doc::Handle(handle)).expect("the entity").common.xdata.iter().map(|t| (t.code, t.value.clone())).collect()
}

/// `d` saved and opened again, as `name` in `version`.
fn saved(d: &Drawing, name: &str, version: Version) -> Drawing {
    let bytes = write_with(d, name, &SaveOptions { version: Some(version), ..Default::default() }).expect("write");
    cadcraft_io::read(&bytes, name).expect("read again")
}

/// The files the tests save: DWG doesn't exist on every target.
fn formats() -> Vec<(&'static str, Version)> {
    let dxf = [Version::R2000, Version::R2010, Version::R2018].map(|v| ("a.dxf", v));
    #[cfg(not(target_arch = "wasm32"))]
    {
        cadcraft_io::dwg_worker::allow_in_process();
        dxf.into_iter().chain(Version::ALL.map(|v| ("a.dwg", v))).collect()
    }
    #[cfg(target_arch = "wasm32")]
    dxf.to_vec()
}

// Three static columns as the ezdxf documentation shows them, the second and third in texts of
// their own ("Static Columns R2000"):
// https://ezdxf.readthedocs.io/en/stable/dxfinternals/entities/mtext.html
const STATIC: &str = "1000 ACAD_MTEXT_COLUMN_INFO_BEGIN 1070 75 1070 1 1070 79 1070 0 1070 76 1070 3 1070 78 1070 0 \
    1070 48 1040 50.0 1070 49 1040 12.5 1000 ACAD_MTEXT_COLUMN_INFO_END ";
const HEIGHT: &str = "1000 ACAD_MTEXT_DEFINED_HEIGHT_BEGIN 1070 46 1040 150.0 1000 ACAD_MTEXT_DEFINED_HEIGHT_END ";
const LINKED: &str = "1000 ACAD_MTEXT_COLUMNS_BEGIN 1070 47 1070 3 1005 1B4 1005 1B5 1000 ACAD_MTEXT_COLUMNS_END ";

#[test]
fn columns_in_extended_data_are_read_and_written_from_the_model() {
    let manual = "1000 ACAD_MTEXT_COLUMN_INFO_BEGIN 1070 75 1070 2 1070 79 1070 0 1070 76 1070 3 1070 78 1070 1 \
        1070 48 1040 50.0 1070 49 1040 12.5 1070 50 1070 3 1040 48.0 1040 76.0 1040 0.0 1000 ACAD_MTEXT_COLUMN_INFO_END ";
    let c = MTextColumns { kind: MTextColumnType::Static, count: 3, gutter: 12.5, height: 150.0, ..Default::default() };
    let m = MTextColumns { kind: MTextColumnType::Dynamic, height: 76.0, heights: vec![48.0, 76.0, 0.0], flow_reversed: true, ..c.clone() };
    // Other strings in the same run are not CADCraft's to write, and stay; a second definition goes,
    // and so does the start of one that never ends.
    let more = format!("{STATIC}1000 OTHER {HEIGHT}1000 ACAD_MTEXT_COLUMN_INFO_BEGIN 1000 MORE {STATIC}");
    let d = drawing_of(&(mtext_record("A1", 0.0, 62.7, &more) + &mtext_record("A2", 0.0, 62.7, manual)));
    assert_eq!((mtext_at(&d, "A1").width, mtext_at(&d, "A1").columns), (50.0, Some(c.clone())));
    assert_eq!((mtext_at(&d, "A2").width, mtext_at(&d, "A2").columns), (50.0, Some(m.clone())));
    // Changed columns are what every file holds, not the definition that was read.
    let mut edited = d.clone();
    let changed = MTextColumns { count: 2, height: 90.0, ..c };
    set_mtext(&mut edited, 0xA1, |t| t.columns = Some(changed.clone()));
    for (name, version) in formats() {
        let back = saved(&edited, name, version);
        assert_eq!(mtext_at(&back, "A1").columns, Some(changed.clone()), "{name} {version:?}");
        assert_eq!(mtext_at(&back, "A2").columns, Some(m.clone()), "{name} {version:?}");
        let kept = [(1001, "ACAD"), (1000, "OTHER"), (1000, "MORE")].map(|(code, v)| (code, v.to_string()));
        assert_eq!(xdata_of(&back, 0xA1), kept, "{name} {version:?}");
    }
}

#[test]
fn columns_that_are_texts_of_their_own_get_the_column_width() {
    // The total width of the three columns is 175: at that, the second would run over the third.
    let d = drawing_of(
        &(mtext_record("1B3", 0.0, 62.7, &format!("{STATIC}{LINKED}{HEIGHT}"))
            + &mtext_record("1B4", 62.5, 175.0, HEIGHT)
            + &mtext_record("1B5", 125.0, 175.0, HEIGHT)
            + &mtext_record("1B6", 0.0, 175.0, HEIGHT)),
    );
    let widths = |d: &Drawing| ["1B3", "1B4", "1B5", "1B6"].map(|h| mtext_at(d, h).width);
    assert_eq!(widths(&d), [50.0, 50.0, 50.0, 175.0], "the last is no column");
    // Each holds its own column's text only, so none of them is in columns.
    assert!(d.model.iter().all(|e| matches!(&e.kind, EntityKind::MText(t) if t.columns.is_none())));
    // A width given to one of them afterwards stays, the total width too, and so do the others'
    // handles.
    for (first, second) in [(70.0, 80.0), (0.0, 80.0), (50.0, 175.0)] {
        let mut edited = d.clone();
        set_mtext(&mut edited, 0x1B3, |t| t.width = first);
        set_mtext(&mut edited, 0x1B4, |t| t.width = second);
        for (name, version) in formats() {
            let back = saved(&edited, name, version);
            assert_eq!(widths(&back), [first, second, 50.0, 175.0], "{name} {version:?}");
            assert_eq!(mtext_at(&back, "1B3").columns, None, "{name} {version:?}");
            let linked: Vec<_> = xdata_of(&back, 0x1B3).into_iter().filter(|(code, _)| *code == 1005).map(|(_, v)| v).collect();
            // A 2018 DWG has no form for them: there the texts are on their own.
            let kept: &[&str] = if (name, version) == ("a.dwg", Version::R2018) { &[] } else { &["1B4", "1B5"] };
            assert_eq!(linked, kept, "{name} {version:?}");
        }
    }
    // Given columns, the first holds its text in them: the definition that was read is gone.
    let c = MTextColumns { kind: MTextColumnType::Static, count: 2, gutter: 5.0, height: 40.0, ..Default::default() };
    let mut edited = d.clone();
    set_mtext(&mut edited, 0x1B3, |t| t.columns = Some(c.clone()));
    for (name, version) in formats() {
        assert_eq!(mtext_at(&saved(&edited, name, version), "1B3").columns, Some(c.clone()), "{name} {version:?}");
    }
}

#[test]
fn an_infinite_total_width_changes_no_text() {
    let huge = STATIC.replace("50.0", "1e308");
    let d = drawing_of(&(mtext_record("1B3", 0.0, 62.7, &format!("{huge}{LINKED}{HEIGHT}")) + &mtext_record("1B4", 62.5, 80.0, HEIGHT)));
    assert_eq!(mtext_at(&d, "1B4").width, 80.0);
}

#[test]
fn annotative_columns_that_are_texts_of_their_own_get_the_column_width() {
    // The file holds the widths at the text's default scale, here 1:2: a column width of 100, and
    // 3 * 100 + 2 * 12.5 for the second column, without CADCraft's mark that this is its own width.
    let mut d = drawing_of(&(mtext_record("1B3", 0.0, 62.7, &format!("{STATIC}{LINKED}{HEIGHT}")) + &mtext_record("1B4", 62.5, 175.0, HEIGHT)));
    let scale = cadcraft_doc::AnnoScale::new("1:2", 1.0, 2.0);
    for (h, width) in [(0x1B3, 50.0), (0x1B4, 162.5)] {
        set_mtext(&mut d, h, |t| t.width = width);
        d.model.modify(cadcraft_doc::Handle(h), |e| e.common.anno_scales = vec![scale.clone()]);
    }
    let ours = String::from_utf8(write_with(&d, "a.dxf", &SaveOptions { version: Some(Version::R2010), ..Default::default() }).expect("write"));
    let ours = ours.expect("text");
    let other = ours.replace("1001\r\nCADCRAFT\r\n1000\r\nCOLUMN_WIDTH\r\n", "");
    assert_ne!(other, ours);
    let back = read_dxf(other.as_bytes()).expect("read again");
    assert_eq!(back.entity(cadcraft_doc::Handle(0x1B4)).map(|e| e.common.anno_scales.len()), Some(1), "still annotative");
    assert_eq!((mtext_at(&back, "1B3").width, mtext_at(&back, "1B4").width), (50.0, 50.0));
}

#[test]
fn extended_data_that_only_looks_like_columns_is_kept() {
    let odd = "1000 ACAD_MTEXT_COLUMN_INFO_BEGIN 1070 75 1070 1 1070 48 1000 ACAD_MTEXT_COLUMN_INFO_END ";
    let of_another = "1001 ACME 1000 ACAD_MTEXT_COLUMN_INFO_BEGIN 1070 48 1040 999.0 1000 ACAD_MTEXT_COLUMN_INFO_END \
        1000 ACAD_MTEXT_COLUMNS_BEGIN 1005 A1 1000 ACAD_MTEXT_COLUMNS_END ";
    let d = drawing_of(
        &(mtext_record("A1", 0.0, 62.7, &format!("{odd}{LINKED}{of_another}"))
            + &mtext_record("1B4", 62.5, 80.0, HEIGHT)
            + &mtext_record("1B5", 125.0, 80.0, HEIGHT)),
    );
    let read = xdata_of(&d, 0xA1);
    let acme = read.iter().position(|(_, v)| v == "ACME").expect("the other application's data");
    for (name, version) in formats() {
        // A 2018 DWG would get columns from the first application's.
        let kept = if (name, version) == ("a.dwg", Version::R2018) { &read[acme..] } else { &read[..] };
        assert_eq!(xdata_of(&saved(&d, name, version), 0xA1), kept, "{name} {version:?}");
    }
}
