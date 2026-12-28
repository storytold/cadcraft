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
