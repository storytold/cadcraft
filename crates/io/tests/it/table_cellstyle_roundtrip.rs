//! Table cell styles, row/cell styles and formulas survive a DXF round trip (#534); other readers
//! get the documented TABLESTYLE groups and a block drawn with the styles.

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::*;
use cadcraft_geom::Vec3;
use cadcraft_io::SaveOptions;
use craft_dxf::Version;

#[test]
fn modern_table_cell_values_have_reference_groups() {
    for (rows, cols, merged) in [(3, 2, false), (4, 3, true)] {
        let mut d = Drawing::new_imperial();
        let mut cells: Vec<Vec<TableCell>> = (0..rows)
            .map(|row| (0..cols).map(|col| TableCell { text: format!("{}{}", (b'A' + col as u8) as char, row + 1), ..Default::default() }).collect())
            .collect();
        if merged {
            cells[0][0].text = "Title".into();
            cells[0][0].merged = Some((1, cols as u32));
            cells[0][1].text = "CoveredText".repeat(30);
            cells[0][2].text.clear();
        }
        let table = Table { col_widths: vec![2.0; cols], row_heights: vec![0.5; rows], cells, title: merged, ..Table::default() };
        d.add(&Space::Model, Common::default(), EntityKind::Table(table.clone())).unwrap();
        if !merged {
            let bytes = cadcraft_io::write_with(&d, "t.dxf", &SaveOptions { version: Some(Version::R2018), binary: true }).unwrap();
            assert_eq!(first_table(&cadcraft_io::read(&bytes, "t.dxf").unwrap()).cells, table.cells);
        }
        for version in [Version::R2007, Version::R2010, Version::R2013, Version::R2018] {
            let bytes = cadcraft_io::write_with(&d, "t.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
            let text = String::from_utf8(bytes.clone()).unwrap();
            let lines: Vec<_> = text.lines().map(str::trim).collect();
            let pairs: Vec<_> = lines.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect();
            let start = pairs.iter().position(|p| *p == ("0", "ACAD_TABLE")).unwrap();
            let end = start + 1 + pairs[start + 1..].iter().position(|p| p.0 == "0").unwrap();
            let values: Vec<String> = pairs[start..end]
                .split_inclusive(|p| *p == ("304", "ACVALUE_END"))
                .filter(|block| block.contains(&("301", "CELL_VALUE")))
                .map(|block| block.iter().filter(|p| p.0 == "302" || p.0 == "303").map(|p| p.1).collect())
                .collect();
            assert_eq!(values, table.cells.iter().flatten().map(|cell| cell.text.clone()).collect::<Vec<_>>());
            assert_eq!(pairs[start..end].iter().filter(|p| **p == ("301", "CELL_VALUE")).count(), rows * cols);
            assert_eq!(pairs[start..end].iter().filter(|p| **p == ("304", "ACVALUE_END")).count(), rows * cols);
            let value_start = start + pairs[start..end].iter().position(|p| *p == ("301", "CELL_VALUE")).unwrap();
            let value_end = value_start + pairs[value_start..end].iter().position(|p| *p == ("304", "ACVALUE_END")).unwrap();
            let cell_start = start + pairs[start..end].iter().position(|p| *p == ("171", "1")).unwrap();
            assert!(pairs[cell_start..value_start].contains(&("92", "0")));
            let first_text = if merged { "Title" } else { "A1" };
            assert_eq!(
                &pairs[value_start..=value_end],
                &[
                    ("301", "CELL_VALUE"),
                    ("93", "4"),
                    ("90", "4"),
                    ("1", first_text),
                    ("94", "0"),
                    ("300", ""),
                    ("302", first_text),
                    ("304", "ACVALUE_END")
                ]
            );
            if merged {
                assert_eq!(
                    &pairs[cell_start..=value_end],
                    &[
                        ("171", "1"),
                        ("172", "0"),
                        ("173", "0"),
                        ("174", "0"),
                        ("175", "3"),
                        ("176", "1"),
                        ("91", "0"),
                        ("92", "0"),
                        ("178", "0"),
                        ("145", "0.0"),
                        ("301", "CELL_VALUE"),
                        ("93", "4"),
                        ("90", "4"),
                        ("1", "Title"),
                        ("94", "0"),
                        ("300", ""),
                        ("302", "Title"),
                        ("304", "ACVALUE_END")
                    ]
                );
                let covered_start = cell_start + 1 + pairs[cell_start + 1..end].iter().position(|pair| *pair == ("171", "1")).unwrap();
                let covered_end = covered_start + pairs[covered_start..end].iter().position(|pair| *pair == ("304", "ACVALUE_END")).unwrap();
                let covered = &pairs[covered_start..=covered_end];
                assert!(covered.contains(&("173", "1")));
                assert!(covered.iter().any(|p| p.0 == "303"));
                assert_eq!(covered.iter().filter(|p| p.0 == "303" || p.0 == "302").map(|p| p.1).collect::<String>(), table.cells[0][1].text);
                let empty_start = covered_end + 1 + pairs[covered_end + 1..end].iter().position(|p| *p == ("171", "1")).unwrap();
                let empty_end = empty_start + pairs[empty_start..end].iter().position(|p| *p == ("304", "ACVALUE_END")).unwrap();
                assert!(pairs[empty_start..=empty_end].contains(&("173", "1")));
                assert_eq!(
                    pairs[empty_start..=empty_end].iter().filter(|p| p.0 == "302" || p.0 == "303").copied().collect::<Vec<_>>(),
                    vec![("302", "")]
                );
            }
            assert_eq!(first_table(&cadcraft_io::read(&bytes, "t.dxf").unwrap()).cells, table.cells);
        }
        if merged {
            let bytes = cadcraft_io::write_with(&d, "t.dxf", &SaveOptions { version: Some(Version::R2004), binary: false }).unwrap();
            let text = String::from_utf8(bytes).unwrap();
            let lines: Vec<_> = text.lines().map(str::trim).collect();
            let pairs: Vec<_> = lines.as_chunks::<2>().0.iter().map(|pair| (pair[0], pair[1])).collect();
            let start = pairs.iter().position(|pair| *pair == ("0", "ACAD_TABLE")).unwrap();
            let end = start + 1 + pairs[start + 1..].iter().position(|pair| pair.0 == "0").unwrap();
            let mut values = Vec::new();
            let mut value = String::new();
            let cell_start = start + pairs[start..end].iter().position(|pair| *pair == ("171", "1")).unwrap();
            for &(code, chunk) in &pairs[cell_start..end] {
                if code == "2" || code == "1" {
                    value.push_str(chunk);
                    if code == "1" {
                        values.push(std::mem::take(&mut value));
                    }
                }
            }
            assert_eq!(values, table.cells.iter().flatten().map(|cell| cell.text.clone()).collect::<Vec<_>>());
        }
    }
}

#[test]
fn formatted_cell_text_reads_without_typed_text() {
    // Synthetic DXF with one complete value and one value split across chunks.
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nACAD_TABLE\n100\nAcDbTable\n91\n1\n92\n2\n171\n1\n301\nCELL_VALUE\n302\nSingle\n304\nACVALUE_END\n171\n1\n301\nCELL_VALUE\n303\nFirst \n302\nsecond\n304\nACVALUE_END\n0\nENDSEC\n0\nEOF\n";
    let table = first_table(&cadcraft_io::read(dxf.as_bytes(), "table.dxf").unwrap());
    assert_eq!(table.cells[0][0].text, "Single");
    assert_eq!(table.cells[0][1].text, "First second");
}

#[test]
fn legacy_table_cell_text_stays_in_legacy_groups() {
    let (drawing, table) = sample();
    for version in [Version::R2000, Version::R2004] {
        let bytes = cadcraft_io::write_with(&drawing, "t.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        let lines: Vec<_> = text.lines().map(str::trim).collect();
        let pairs: Vec<_> = lines.as_chunks::<2>().0.iter().map(|pair| (pair[0], pair[1])).collect();
        let start = pairs.iter().position(|pair| *pair == ("0", "ACAD_TABLE")).unwrap();
        let end = start + 1 + pairs[start + 1..].iter().position(|pair| pair.0 == "0").unwrap();
        assert!(!pairs[start..end].iter().any(|pair| matches!(pair.0, "301" | "302" | "303" | "304")));
        let values: Vec<_> = pairs[start..end].iter().filter(|pair| pair.0 == "1").map(|pair| pair.1).collect();
        assert_eq!(values, table.cells.iter().flatten().map(|cell| cell.text.as_str()).collect::<Vec<_>>());
        assert_eq!(first_table(&cadcraft_io::read(&bytes, "t.dxf").unwrap()).cells, table.cells);
    }
}

#[test]
fn long_modern_cell_text_roundtrips() {
    let mut d = Drawing::new_imperial();
    let value = "éabc".repeat(140);
    let table = Table {
        col_widths: vec![2.0],
        row_heights: vec![0.5],
        cells: vec![vec![TableCell { text: value.clone(), ..Default::default() }]],
        ..Table::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    for version in [Version::R2007, Version::R2018] {
        let bytes = cadcraft_io::write_with(&d, "t.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        let lines: Vec<_> = text.lines().collect();
        let pairs: Vec<_> = lines.as_chunks::<2>().0.iter().map(|pair| (pair[0].trim(), pair[1])).collect();
        let start = pairs.iter().position(|pair| *pair == ("301", "CELL_VALUE")).unwrap();
        let end = start + pairs[start..].iter().position(|pair| *pair == ("304", "ACVALUE_END")).unwrap();
        let formatted: String = pairs[start..end].iter().filter(|pair| matches!(pair.0, "302" | "303")).map(|pair| pair.1).collect();
        assert_eq!(formatted, value);
        assert_eq!(first_table(&cadcraft_io::read(&bytes, "t.dxf").unwrap()).cells[0][0].text, value);
    }
}

fn sample() -> (Drawing, Table) {
    let mut d = Drawing::new_imperial();
    let mut st = TableStyle { name: "Costs".into(), text_height: 0.2, margin: 0.05, ..TableStyle::default() };
    let mut header = st.cell_style(CellStyle::HEADER);
    header.fill = Some(Color::Index(2));
    header.text_color = Color::Index(5);
    header.borders.bottom.lineweight = Lineweight::Mm100(50);
    st.set_cell_style(header);
    let mut totals = st.cell_style(CellStyle::DATA);
    totals.name = "Totals".into();
    totals.fill = Some(Color::True(Rgb(10, 200, 30)));
    totals.align = 6;
    totals.format = CellFormat::Decimal;
    totals.precision = 3;
    totals.margin_h = 0.12;
    totals.borders.inside_v.visible = false;
    st.set_cell_style(totals);
    d.table_styles.push(st);
    let cell = |t: &str| TableCell { text: t.into(), ..Default::default() };
    let mut cells =
        vec![vec![cell("Costs"), cell("")], vec![cell("Item"), cell("Cost")], vec![cell("a"), cell("1")], vec![cell("Total"), cell("1.000")]];
    cells[0][0].merged = Some((1, 2));
    cells[3][1].formula = Some("=Sum(B3:B3)".into());
    cells[2][1].style = "Totals".into();
    let t = Table {
        insert: Vec3::new(1.0, 10.0, 0.0),
        col_widths: vec![3.0, 2.0],
        row_heights: vec![0.6, 0.4, 0.4, 0.4],
        cells,
        style: "Costs".into(),
        text_height: 0.2,
        title: true,
        header: true,
        row_styles: vec![String::new(), String::new(), String::new(), "Totals".into()],
        ..Table::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(t.clone())).unwrap();
    (d, t)
}

fn first_table(d: &Drawing) -> Table {
    d.model.iter().find_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t.clone()) } else { None }).unwrap()
}

#[test]
fn cell_styles_rows_and_formulas_roundtrip() {
    let (d, t) = sample();
    let bytes = cadcraft_io::write(&d, "t.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "t.dxf").unwrap();
    let st = back.table_styles.iter().find(|s| s.name == "Costs").unwrap();
    assert_eq!(st, d.table_styles.iter().find(|s| s.name == "Costs").unwrap());
    assert_eq!(first_table(&back), t);
    // And again (our own file read back writes the same).
    let again = cadcraft_io::read(&cadcraft_io::write(&back, "t.dxf").unwrap(), "t.dxf").unwrap();
    assert_eq!(first_table(&again), t);
    // Plain styles stay plain.
    let std = back.table_styles.iter().find(|s| s.name == "Standard").unwrap();
    assert!(std.cell_styles.is_empty());
}

/// A Data style with its own height says nothing about the heights of the title and the header.
#[test]
fn a_data_style_of_its_own_height_leaves_the_style_height_alone() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    let mut st = TableStyle { name: "Doors".into(), text_height: 4.0, margin: 1.5, ..TableStyle::default() };
    let mut data = st.cell_style(CellStyle::DATA);
    data.text_height = 3.0;
    st.set_cell_style(data);
    d.table_styles.push(st.clone());
    let mut files = vec![("t.dxf", Version::R2000), ("t.dxf", Version::R2018)];
    // The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526).
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        files.push(("t.dwg", Version::R2018));
    }
    for (file, version) in files {
        let options = SaveOptions { version: Some(version), binary: false };
        let back = cadcraft_io::read(&cadcraft_io::write_with(&d, file, &options).unwrap(), file).unwrap();
        let read = back.table_styles.iter().find(|s| s.name == st.name).unwrap();
        assert_eq!((read.text_height, read.margin), (st.text_height, st.margin), "{file} {version:?}");
        for kind in [CellStyle::TITLE, CellStyle::HEADER, CellStyle::DATA] {
            assert_eq!(read.cell_style(kind).text_height, st.cell_style(kind).text_height, "{file} {version:?} {kind}");
        }
    }
}

/// Another program changed the height and the margins in the groups but kept our xdata.
#[test]
fn a_height_and_margin_changed_since_come_from_the_groups() {
    // The style lists its own Header or Data, with a fill and the style's height.
    for (listed, unlisted) in [(CellStyle::HEADER, CellStyle::DATA), (CellStyle::DATA, CellStyle::HEADER)] {
        let mut d = Drawing::new_metric();
        let mut st = TableStyle { name: "Doors".into(), text_height: 4.0, margin: 1.5, ..TableStyle::default() };
        let filled = CellStyle { fill: Some(Color::Index(2)), ..st.cell_style(listed) };
        st.set_cell_style(filled);
        d.table_styles.push(st.clone());
        let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let (mut own, mut edited) = (false, String::new());
        for [code, value] in lines.as_chunks::<2>().0 {
            if code.trim() == "0" {
                own = *value == "TABLESTYLE";
            }
            let value = match code.trim() {
                "140" if own => "5.0",
                "40" | "41" if own => "2.0",
                _ => *value,
            };
            edited += &format!("{code}\r\n{value}\r\n");
        }
        let back = cadcraft_io::read(edited.as_bytes(), "t.dxf").unwrap();
        let read = back.table_styles.iter().find(|s| s.name == st.name).unwrap();
        assert_eq!((read.text_height, read.margin, read.cell_style(unlisted).text_height), (5.0, 2.0, 5.0), "{listed} listed");
    }
}

/// A TABLESTYLE from another writer has Data, Title and Header in that order (#5231).
#[test]
fn title_and_header_from_the_file_keep_their_own_settings() {
    let dxf = "0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n3\nParts\n350\nA\n\
               0\nTABLESTYLE\n5\nA\n100\nAcDbTableStyle\n7\nStandard\n140\n2.5\n\
               7\nStandard\n140\n5\n170\n4\n7\nStandard\n140\n3\n170\n6\n0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let st = d.table_styles.iter().find(|s| s.name == "Parts").unwrap();
    let title = st.cell_style(CellStyle::TITLE);
    let header = st.cell_style(CellStyle::HEADER);
    assert_eq!((title.text_height, title.align), (5.0, 4));
    assert_eq!((header.text_height, header.align), (3.0, 6));
}

/// Inspect what another reader sees. Our own named cell styles would hide a swap on reopening.
#[test]
fn title_precedes_header_in_the_saved_table_style() {
    cadcraft_io::dwg_worker::allow_in_process();
    let (d, _) = sample();
    let st = d.table_styles.iter().find(|s| s.name == "Costs").unwrap();
    let mut files = vec![cadcraft_io::write(&d, "t.dxf").unwrap()];
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        let dwg = cadcraft_io::write(&d, "t.dwg").unwrap();
        files.push(craft_dwg::dwg_to_dxf(&dwg).unwrap());
    }
    for bytes in files {
        let tags = craft_dxf::parse(&bytes).unwrap();
        let style = tags.split(|t| t.code == 0).find(|r| r.iter().any(|t| t.code == 1000 && t.str() == "CELLSTYLES")).unwrap();
        let heights: Vec<_> = style.iter().filter(|t| t.code == 140).map(|t| t.f64()).collect();
        assert_eq!(heights, [CellStyle::DATA, CellStyle::TITLE, CellStyle::HEADER].map(|kind| st.cell_style(kind).text_height));
    }
}

/// Older CADCraft files had no CELLSTYLES data for plain styles. Only our files used the
/// reverse order, even when a foreign file happens to have exactly the same heights.
#[test]
fn plain_title_and_header_in_older_cadcraft_files_remain_implicit() {
    let d = Drawing::new_metric();
    let st = d.table_styles.iter().find(|s| s.name == "Standard").unwrap();
    let mut tags = older_dxf(&d, "Standard");
    strip_last_style_xdata(&mut tags);
    let text = craft_dxf::write_ascii(&tags);
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert_eq!(back.table_styles.iter().find(|s| s.name == st.name).unwrap(), st);

    let foreign = text.replace("CADCRAFT_HANDSEED", "OTHER_HANDSEED");
    let back = cadcraft_io::read_dxf(foreign.as_bytes()).unwrap();
    let read = back.table_styles.iter().find(|s| s.name == st.name).unwrap();
    assert_eq!(read.cell_style(CellStyle::HEADER).text_height, st.cell_style(CellStyle::TITLE).text_height);
    check_saved_rows(&foreign, read);
}

/// The groups of the table style `name` in the file of `d`, whose styles are written in order.
fn style_tags<'a>(tags: &'a mut [craft_dxf::Tag], d: &Drawing, name: &str) -> &'a mut [craft_dxf::Tag] {
    let at = d.table_styles.iter().position(|s| s.name == name).unwrap();
    let mut styles = tags.split_mut(|t| t.code == 0).filter(|r| r.iter().any(|t| t.code == 100 && t.str() == "AcDbTableStyle"));
    styles.nth(at).unwrap()
}

/// The file of `d` with its table style `name` as older CADCraft versions wrote it: the header's
/// groups before the title's, and no mark of the order.
fn older_dxf(d: &Drawing, name: &str) -> Vec<craft_dxf::Tag> {
    let mut tags = craft_dxf::parse(&cadcraft_io::write(d, "t.dxf").unwrap()).unwrap();
    let style = style_tags(&mut tags, d, name);
    let starts: Vec<usize> = (0..style.len()).filter(|i| style[*i].code == 7).collect();
    let [_, title, header] = starts[..] else { panic!("{} cell types", starts.len()) };
    style[title..header + (header - title)].rotate_left(header - title);
    tags.retain(|t| !(t.code == 1000 && t.str() == "TITLEFIRST"));
    tags
}

/// Strip the last TABLESTYLE's xdata to model a lost payload or a style from another writer.
fn strip_last_style_xdata(tags: &mut Vec<craft_dxf::Tag>) {
    let start = tags.iter().rposition(|t| t.code == 0 && t.str() == "TABLESTYLE").unwrap() + 1;
    let end = start + tags[start..].iter().position(|t| t.code == 0).unwrap();
    if let Some(i) = tags[start..end].iter().position(|t| t.code == 1001) {
        tags.drain(start + i..end);
    }
}

/// Read each generated input, save it in the same format, and reopen it.
fn check_saved_rows(dxf: &str, expected: &TableStyle) {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut files = vec![("t.dxf", dxf.as_bytes().to_vec())];
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        files.push(("t.dwg", craft_dwg::dxf_to_dwg(dxf.as_bytes()).unwrap()));
    }
    let mut mismatches = Vec::new();
    for (file, bytes) in files {
        let opened = cadcraft_io::read(&bytes, file).unwrap();
        let saved = cadcraft_io::write(&opened, file).unwrap();
        let reopened = cadcraft_io::read(&saved, file).unwrap();
        for (stage, drawing) in [("open", &opened), ("reopen", &reopened)] {
            let style = drawing.table_styles.iter().find(|s| s.name == expected.name).unwrap();
            for kind in [CellStyle::TITLE, CellStyle::HEADER] {
                let row = style.cell_style(kind);
                if row != expected.cell_style(kind) {
                    mismatches.push((file, stage, kind, row));
                }
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}, expected {expected:?}");
}

/// Older DWG saves lost the style's xdata even for user-defined heights (#3132, #5231).
#[test]
fn older_custom_rows_survive_without_cell_styles() {
    let mut d = Drawing::new_metric();
    let st = &mut d.table_styles[0];
    st.set_cell_style(CellStyle { text_height: 5.0, align: 4, ..st.cell_style(CellStyle::TITLE) });
    let mut header = st.cell_style(CellStyle::HEADER);
    header.text_height = 3.0;
    header.fill = Some(Color::Index(2));
    header.borders.bottom.visible = false;
    st.set_cell_style(header);
    let expected = st.clone();
    let mut tags = older_dxf(&d, "Standard");
    strip_last_style_xdata(&mut tags);
    check_saved_rows(&craft_dxf::write_ascii(&tags), &expected);
}

#[test]
fn an_unnamed_table_style_cannot_change_the_order_of_legacy_rows() {
    use craft_dxf::Tag;
    let mut d = Drawing::new_metric();
    let st = &mut d.table_styles[0];
    for (kind, height) in [(CellStyle::TITLE, 5.0), (CellStyle::HEADER, 3.0)] {
        st.set_cell_style(CellStyle { text_height: height, ..st.cell_style(kind) });
    }
    let mut tags = older_dxf(&d, "Standard");
    strip_last_style_xdata(&mut tags);
    let at = tags.iter().position(|t| t.code == 0 && t.str() == "TABLESTYLE").unwrap();
    // A record in OBJECTS without a dictionary entry.
    tags.splice(
        at..at,
        [Tag::s(0, "TABLESTYLE"), Tag::s(5, "ABCDEF"), Tag::s(100, "AcDbTableStyle"), Tag::s(1001, "CADCRAFT"), Tag::s(1000, "TITLEFIRST")],
    );
    let back = cadcraft_io::read_dxf(craft_dxf::write_ascii(&tags).as_bytes()).unwrap();
    for kind in [CellStyle::TITLE, CellStyle::HEADER] {
        assert_eq!(back.table_styles[0].cell_style(kind).text_height, d.table_styles[0].cell_style(kind).text_height, "{kind}");
    }
}

/// An edit can give a new style exactly the heights of the old defaults in reverse.
/// A style another writer added to the same file has no CADCraft markers of its own.
#[test]
fn edited_plain_and_added_styles_keep_the_new_row_order() {
    let mut d = Drawing::new_metric();
    for name in ["Standard", "Added"] {
        if name == "Added" {
            d.table_styles.push(TableStyle { name: name.into(), ..TableStyle::metric() });
        }
        let mut tags = craft_dxf::parse(&cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
        if name == "Added" {
            strip_last_style_xdata(&mut tags);
        }
        let style = style_tags(&mut tags, &d, name);
        let mut expected = TableStyle { name: name.into(), ..TableStyle::metric() };
        let mut heights = style.iter_mut().filter(|t| t.code == 140).skip(1);
        std::mem::swap(heights.next().unwrap(), heights.next().unwrap());
        *style.iter_mut().filter(|t| t.code == 170).nth(1).unwrap() = craft_dxf::Tag::i(170, 4);
        let title = expected.cell_style(CellStyle::TITLE);
        let header = expected.cell_style(CellStyle::HEADER);
        expected.set_cell_style(CellStyle { text_height: header.text_height, align: 4, ..title });
        expected.set_cell_style(CellStyle { text_height: title.text_height, ..header });
        check_saved_rows(&craft_dxf::write_ascii(&tags), &expected);
    }
}

/// The groups of an older file are read in its order when its cell styles can't be (#5231).
#[test]
fn an_older_file_with_damaged_cell_styles_keeps_its_title_and_header() {
    let (mut d, _) = sample();
    let st = d.table_styles.iter_mut().find(|s| s.name == "Costs").unwrap();
    st.set_cell_style(CellStyle { text_height: 0.5, align: 4, ..st.cell_style(CellStyle::TITLE) });
    let st = st.clone();
    let current = craft_dxf::parse(&cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    for (tags, file) in [(older_dxf(&d, "Costs"), "older"), (current, "current")] {
        let damaged = craft_dxf::write_ascii(&tags).replace("{\"v\":1,", "{\"v\":1;");
        let back = cadcraft_io::read_dxf(damaged.as_bytes()).unwrap();
        let read = back.table_styles.iter().find(|s| s.name == "Costs").unwrap();
        assert!(!read.has_cell_style("Totals"), "{file}: the cell styles were still read");
        for kind in [CellStyle::TITLE, CellStyle::HEADER] {
            let look = |s: &TableStyle| {
                let c = s.cell_style(kind);
                (c.text_height, c.align, c.fill, c.text_color, c.borders)
            };
            assert_eq!(look(read), look(&st), "{file}: {kind}");
        }
    }
}

/// A plain style of an older file that another program changed since still has its rows in the
/// older order: the change stays on its row, and the other row stays implicit (#5231).
#[test]
fn a_plain_style_of_an_older_file_keeps_a_later_change_on_its_row() {
    let mut d = Drawing::new_metric();
    d.text_styles.push(cadcraft_doc::TextStyle { name: "NOTES".into(), ..Default::default() });
    let st = d.table_styles.iter().find(|s| s.name == "Standard").unwrap();
    let mut tags = older_dxf(&d, "Standard");
    let style = style_tags(&mut tags, &d, "Standard");
    *style.iter_mut().filter(|t| t.code == 7).nth(2).unwrap() = craft_dxf::Tag::s(7, "NOTES");
    let back = cadcraft_io::read_dxf(craft_dxf::write_ascii(&tags).as_bytes()).unwrap();
    let read = back.table_styles.iter().find(|s| s.name == "Standard").unwrap();
    let title = CellStyle { text_style: "NOTES".into(), ..st.cell_style(CellStyle::TITLE) };
    assert_eq!(read.cell_styles, [title]);
}

#[test]
fn documented_groups_carry_the_builtin_styles() {
    let (d, _) = sample();
    let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    // Without our xdata a reader still gets the header fill and colours from the groups.
    let foreign = text.replace("CELLSTYLES", "SOMETHING_ELSE");
    let back = cadcraft_io::read(foreign.as_bytes(), "t.dxf").unwrap();
    let st = back.table_styles.iter().find(|s| s.name == "Costs").unwrap();
    let h = st.cell_style(CellStyle::HEADER);
    assert_eq!((h.fill, h.text_color, h.borders.bottom.lineweight), (Some(Color::Index(2)), Color::Index(5), Lineweight::Mm100(50)));
    // The custom style is ours only.
    assert!(!st.has_cell_style("Totals"));
}

#[test]
fn table_block_draws_fills_and_styles() {
    let (d, _) = sample();
    let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    // The (code, value) pairs of the BLOCKS section.
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| if let [a, b] = c { Some((*a, *b)) } else { None }).collect();
    let start = pairs.iter().position(|p| *p == ("2", "BLOCKS")).unwrap();
    let end = start + pairs.iter().skip(start).position(|p| *p == ("0", "ENDSEC")).unwrap();
    let blocks = &pairs[start..end];
    // Two header cells, the custom cell B3 and the two Totals cells.
    assert_eq!(blocks.iter().filter(|p| **p == ("0", "SOLID")).count(), 5);
    // The Totals value is right-aligned (attachment 6).
    let at = blocks.iter().position(|p| *p == ("1", "1.000")).unwrap();
    let mtext = blocks[..at].iter().rposition(|p| *p == ("0", "MTEXT")).unwrap();
    assert!(blocks[mtext..at].contains(&("71", "6")));
}

#[test]
fn hostile_table_xdata_is_ignored() {
    let (d, _) = sample();
    let text = String::from_utf8(cadcraft_io::write(&d, "t.dxf").unwrap()).unwrap();
    // Broken JSON in both payloads: the file still opens, styles fall back to the groups.
    let broken = text.replace("{\"v\":1", "{\"v\":[[[");
    let back = cadcraft_io::read(broken.as_bytes(), "t.dxf").unwrap();
    let t = first_table(&back);
    assert!(t.row_styles.is_empty());
    assert_eq!(t.cells[3][1].text, "1.000");
}

#[test]
fn breaks_and_data_links_roundtrip_and_the_block_draws_the_parts() {
    let (mut d, mut t) = sample();
    t.breaks =
        Some(TableBreak { enabled: true, height: 1.5, spacing: 0.5, offsets: vec![cadcraft_geom::Vec2::new(0.0, -1.0)], ..TableBreak::default() });
    t.data_link = Some(DataLink { path: "costs.csv".into(), start_row: 1 });
    let h = d.model.iter().next().unwrap().handle;
    d.modify_entity(h, |e| e.kind = EntityKind::Table(t.clone())).unwrap();
    let bytes = cadcraft_io::write(&d, "t.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "t.dxf").unwrap();
    assert_eq!(first_table(&back), t);
    // Two parts: the block repeats the header row (Item / Cost).
    let text = String::from_utf8(bytes).unwrap();
    let lines: Vec<_> = text.lines().map(str::trim).collect();
    let pairs: Vec<_> = lines.as_chunks::<2>().0.iter().map(|pair| (pair[0], pair[1])).collect();
    let start = pairs.iter().position(|pair| *pair == ("2", "BLOCKS")).unwrap();
    let end = start + pairs[start..].iter().position(|pair| *pair == ("0", "ENDSEC")).unwrap();
    assert_eq!(pairs[start..end].iter().filter(|pair| **pair == ("1", "Item")).count(), 2, "one header per table part in the block");
}

/// A DWG before 2007 holds 255 bytes in an extended-data string, and a character outside the
/// drawing's code page takes seven of them. Text like the format's own escapes stays as typed.
#[test]
fn names_outside_the_code_page_keep_a_tables_styles_and_formulas() {
    cadcraft_io::dwg_worker::allow_in_process();
    for name in ["Doors", "Uși și ferestre", "门窗表", r"\U+00E9", r"a\b \\U+00E9 \M+5BCFE", "2^3^ 4^J"] {
        let mut d = Drawing::new_metric();
        let mut st = TableStyle { name: "Schedule".into(), ..TableStyle::default() };
        for n in 0..4 {
            st.set_cell_style(CellStyle { name: format!("{name} {n}"), fill: Some(Color::Index(2)), ..st.cell_style(CellStyle::DATA) });
        }
        d.table_styles.push(st.clone());
        let cell = |n: usize| TableCell {
            text: "3".into(),
            style: format!("{name} {n}"),
            formula: Some(format!("=CONCAT(\"{name}\", 1)")),
            ..Default::default()
        };
        let cells: Vec<_> = (0..16).map(|r| vec![cell(r % 4), cell((r + 1) % 4)]).collect();
        let table = Table { col_widths: vec![20.0; 2], row_heights: vec![8.0; 16], cells, style: st.name.clone(), title: false, ..Table::default() };
        d.add(&Space::Model, Common::default(), EntityKind::Table(table.clone())).unwrap();
        let mut files = vec![("t.dxf", Version::R2000), ("t.dxf", Version::R2004)];
        // The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526).
        if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
            files.extend([("t.dwg", Version::R2004), ("t.dwg", Version::R2018)]);
        }
        for (file, version) in files {
            let options = SaveOptions { version: Some(version), binary: false };
            let back = cadcraft_io::read(&cadcraft_io::write_with(&d, file, &options).unwrap(), file).unwrap();
            let read = back.table_styles.iter().find(|s| s.name == st.name).unwrap();
            assert_eq!(read.cell_styles, st.cell_styles, "{file} {version:?} {name}");
            assert_eq!(first_table(&back).cells, table.cells, "{file} {version:?} {name}");
        }
    }
}

/// One object of a DWG holds a limited amount of CADCraft's data, so a large table can lose its
/// formulas there: the save then names that table, and only then.
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn a_dwg_note_names_the_table_whose_formulas_are_not_kept() {
    cadcraft_io::dwg_worker::allow_in_process();
    let formulas = |t: &Table| t.cells.iter().flatten().filter(|c| c.formula.is_some()).count();
    for version in [Version::R2000, Version::R2004, Version::R2007, Version::R2018] {
        // Down to the last row that still fits: the note must agree with the file on both sides.
        let (mut kept, mut lost) = (0, 2000);
        while lost - kept > 1 {
            let rows = usize::midpoint(kept, lost);
            let row =
                |r: usize| vec![TableCell::default(), TableCell { formula: Some(format!("=3.14*(A{}/2)^2&\"Ø门\"", r + 1)), ..Default::default() }];
            let table = Table { col_widths: vec![20.0; 2], row_heights: vec![8.0; rows], cells: (0..rows).map(row).collect(), ..Table::default() };
            let small = Table { row_heights: vec![8.0; 3], cells: (0..3).map(row).collect(), ..table.clone() };
            let mut d = Drawing::new_metric();
            d.add(&Space::Model, Common::default(), EntityKind::Table(small)).unwrap();
            let large = d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
            let bytes = cadcraft_io::write_with(&d, "t.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
            let back = cadcraft_io::read(&bytes, "t.dwg").unwrap();
            let read: Vec<usize> =
                back.model.iter().filter_map(|e| if let EntityKind::Table(t) = &e.kind { Some(formulas(t)) } else { None }).collect();
            let notes = cadcraft_io::dwg_notes(&d, version);
            if read == [3, rows] {
                assert_eq!(notes, Vec::<String>::new(), "{version:?} {rows}");
                kept = rows;
            } else {
                assert_eq!(read, [3, 0], "{version:?} {rows}");
                assert!(matches!(notes.as_slice(), [n] if n.contains(&format!(": {}.", large.hex()))), "{version:?} {rows}: {notes:?}");
                lost = rows;
            }
        }
        assert!(kept > 3 && lost < 2000, "{version:?}: {kept}");
    }
}

/// A power is one character of a DWG, not the six of its JSON escape, and a backslash two, as in
/// JSON, so a schedule of 500 rows of powers or 150 of file paths keeps its formulas (review of
/// #5162).
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn powers_take_no_more_of_a_dwg_than_they_need() {
    cadcraft_io::dwg_worker::allow_in_process();
    let power = |r: usize| format!("=3.14*(B{}/2)^2", r + 3);
    let path = |r: usize| format!(r#"=CONCAT("\\srv\a\b\c\d\e\f\g\h\i\j\k\", A{})"#, r + 1);
    let schedules: [(usize, &dyn Fn(usize) -> String); 2] = [(500, &power), (150, &path)];
    for (rows, formula) in schedules {
        let row = |r: usize| vec![TableCell::default(), TableCell { formula: Some(formula(r)), ..Default::default() }];
        let table = Table { col_widths: vec![20.0; 2], row_heights: vec![8.0; rows], cells: (0..rows).map(row).collect(), ..Table::default() };
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Table(table.clone())).unwrap();
        for version in [Version::R2000, Version::R2004, Version::R2010, Version::R2018] {
            let options = SaveOptions { version: Some(version), binary: false };
            let back = cadcraft_io::read(&cadcraft_io::write_with(&d, "t.dwg", &options).unwrap(), "t.dwg").unwrap();
            assert!(first_table(&back).cells == table.cells, "{version:?} {rows}");
            assert_eq!(cadcraft_io::dwg_notes(&d, version), Vec::<String>::new(), "{version:?} {rows}");
        }
    }
}

/// The table's data is read back for its carets, not the name of its style before it: a DWG names
/// the style and the table's use of it alike.
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn a_table_finds_its_style_with_a_caret_in_a_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let cells = vec![vec![TableCell { formula: Some("=2^3".into()), style: "C^D".into(), ..Default::default() }]];
    let mut d = Drawing::new_metric();
    let mut style = TableStyle { name: "A^B".into(), ..TableStyle::default() };
    d.text_styles.push(TextStyle { name: "T^1".into(), ..TextStyle::default() });
    let own = CellStyle { name: "C^D".into(), text_style: "T^1".into(), ..style.base_cell_style(CellStyle::DATA).unwrap().clone() };
    style.cell_styles.push(own);
    d.table_styles.push(style);
    let table = Table { col_widths: vec![20.0], row_heights: vec![8.0], cells, style: "A^B".into(), ..Table::default() };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table.clone())).unwrap();
    // A DWG 2000 has no table styles.
    for version in [Version::R2004, Version::R2010, Version::R2018] {
        let options = SaveOptions { version: Some(version), binary: false };
        let back = cadcraft_io::read(&cadcraft_io::write_with(&d, "t.dwg", &options).unwrap(), "t.dwg").unwrap();
        let read = first_table(&back);
        let style = back.table_styles.iter().find(|s| s.name == read.style);
        let cell_style =
            style.and_then(|s| s.cell_styles.iter().find(|c| c.name == "C^D")).unwrap_or_else(|| panic!("{version:?}: {:?}", read.style));
        assert!(back.text_style(&cell_style.text_style).is_some(), "{version:?}: {:?}", cell_style.text_style);
        assert_eq!(read.cells, table.cells, "{version:?}");
    }
}

/// Splitting the table's data for a DWG adds nothing to its size, so 690 rows of plain formulas fill
/// a DWG 2018 to its last bytes (review of #5162).
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn a_table_that_just_fits_a_dwg_keeps_its_formulas() {
    cadcraft_io::dwg_worker::allow_in_process();
    let row =
        |r: usize| vec![TableCell::default(), TableCell::default(), TableCell { formula: Some(format!("=A{0}*B{0}", r + 1)), ..Default::default() }];
    let table = Table { col_widths: vec![20.0; 3], row_heights: vec![8.0; 690], cells: (0..690).map(row).collect(), ..Table::default() };
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Table(table.clone())).unwrap();
    let options = SaveOptions { version: Some(Version::R2018), binary: false };
    let back = cadcraft_io::read(&cadcraft_io::write_with(&d, "t.dwg", &options).unwrap(), "t.dwg").unwrap();
    assert!(first_table(&back).cells == table.cells);
    assert_eq!(cadcraft_io::dwg_notes(&d, Version::R2018), Vec::<String>::new());
}

/// The note counts a table's size in the code page the DWG is written in, also when the drawing
/// names one that the DWG writer doesn't know (review of #5162).
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn a_dwg_note_counts_in_the_code_page_of_the_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let row = |r: usize| {
        let formula = Some(format!("=A{}*2", r + 1));
        vec![TableCell::default(), TableCell { formula, style: "门窗明细表".into(), ..Default::default() }]
    };
    let table = Table { col_widths: vec![20.0; 2], row_heights: vec![8.0; 600], cells: (0..600).map(row).collect(), ..Table::default() };
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Table(table.clone())).unwrap();
    for (page, kept) in [("GBK", false), ("ANSI_936", true)] {
        d.header.set_str("DWGCODEPAGE", page);
        let options = SaveOptions { version: Some(Version::R2004), binary: false };
        let back = cadcraft_io::read(&cadcraft_io::write_with(&d, "t.dwg", &options).unwrap(), "t.dwg").unwrap();
        assert_eq!(first_table(&back).cells == table.cells, kept, "{page}");
        assert_eq!(cadcraft_io::dwg_notes(&d, Version::R2004).is_empty(), kept, "{page}");
    }
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn dwg_2004_shortens_the_layer_description_but_keeps_table_formulas() {
    cadcraft_io::dwg_worker::allow_in_process();
    let version = Version::R2004;
    let (mut d, mut table) = sample();
    let description = "墙".repeat(50);
    d.layers.push(Layer { description: description.clone(), ..Layer::new("WALLS") });
    let h = d.model.iter().next().unwrap().handle;
    for text in ["Uși și ferestre".repeat(10), "2^3".repeat(85)] {
        table.cells[1][0].formula = Some(format!("=CONCAT(\"{text}\", 1)"));
        d.modify_entity(h, |e| e.kind = EntityKind::Table(table.clone())).unwrap();
        let data = cadcraft_io::write_with(&d, "t.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
        let back = cadcraft_io::read(&data, "t.dwg").unwrap();
        let kept = &back.layer("WALLS").unwrap().description;
        assert!(!kept.is_empty() && kept.len() < description.len() && description.starts_with(kept));
        assert_eq!(first_table(&back).cells[1][0].formula, table.cells[1][0].formula);
        let notes = cadcraft_io::dwg_notes(&d, version);
        assert!(matches!(notes.as_slice(), [note] if note.contains("description of LAYER \"WALLS\"") && !note.contains("ACAD_TABLE")), "{notes:?}");
    }
}
